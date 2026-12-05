# cspell:ignore caselog datagram DGRAM gettime pidfile PIDFILES pids procs SIGCONT sigstop SIGSTOP
"""The fault injector: freezes the HPC (Autoware and the HPC heartbeat) and thaws it.

It listens on 127.0.0.1:L4SI_INJECTOR_PORT (UDP, one verb per datagram; case/trigger.sh
sends them for the scenario):

- `hpc-lost`: freeze every HPC process. t0 is when the kernel reports them all frozen.
  The zenoh router, the CARLA bridge, scensim's agent and the island keep running.
- `clear`: thaw now.

After `hpc-lost` it thaws by itself L4SI_THAW_AFTER_S (10) after the car stands still, or
after L4SI_FREEZE_MAX_S (60) at the latest, and always when it is stopped.

Freezing (L4SI_FREEZE_METHOD):
- `cgroup`: cgroup v2's cgroup.freeze on a child of L4SI_FREEZE_CGROUP, a delegated cgroup
  the job may write (no root); t0 when cgroup.events reads `frozen 1`.
- `sigstop`: SIGSTOP to each process; t0 when every thread of every process is stopped.
- `auto` (default): cgroup when L4SI_FREEZE_CGROUP is writable, else sigstop. A container
  without a writable cgroup v2 mount (the CI runner's) uses sigstop.

The HPC processes: every descendant of the ego pilot's launch (scensim's stack.json) except
the vehicle side (acb_bridge), scensim's vehicle agent and the launcher, plus the pids in
L4SI_HPC_PIDFILES.
"""

import glob
import json
import os
import signal
import socket
import sys
import time

from autoware_vehicle_msgs.msg import VelocityReport
from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy

from autoware_safety_island_msgs.msg import HpcHeartbeat

PORT = int(os.environ.get("L4SI_INJECTOR_PORT", "47480"))
THAW_AFTER_S = float(os.environ.get("L4SI_THAW_AFTER_S", "10"))
FREEZE_MAX_S = float(os.environ.get("L4SI_FREEZE_MAX_S", "60"))
STANDSTILL_V = 0.05
STANDSTILL_HOLD_S = 0.5
# By program name (the first two words: an interpreter and its script): the vehicle side,
# scensim's agent and the launcher. Not by the whole command line, whose paths name them all.
NOT_HPC = {"acb_bridge", "vehicle_agent", "play_launch", "play_launch_io_helper"}
LOGS = os.environ.get("L4SI_LOGS", "/var/lib/l4si/logs")


def mono():
    return time.clock_gettime(time.CLOCK_MONOTONIC)


def ego_pilot_pid():
    stacks = sorted(glob.glob(os.path.join(LOGS, "*", "stacks", "*", "stack.json")))
    for path in reversed(stacks):
        try:
            with open(path) as fh:
                stack = json.load(fh)
        except (OSError, ValueError):
            continue
        for pilot in stack.get("pilots") or []:
            if pilot.get("entity") == "ego" and pilot.get("pid"):
                return int(pilot["pid"]), path
    return None, None


def children():
    out = {}
    for stat in glob.glob("/proc/[0-9]*/stat"):
        try:
            with open(stat) as fh:
                fields = fh.read().rsplit(")", 1)[1].split()
            out.setdefault(int(fields[1]), []).append(int(stat.split("/")[2]))
        except (OSError, IndexError, ValueError):
            continue
    return out


def program(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as fh:
            words = fh.read().decode(errors="replace").split("\0")[:2]
    except OSError:
        return None
    return {os.path.basename(w) for w in words if w}


def hpc_pids():
    root, stack = ego_pilot_pid()
    pids = []
    if root is not None:
        tree = children()
        todo = [root]
        while todo:
            pid = todo.pop()
            for child in tree.get(pid, []):
                todo.append(child)
                names = program(child)
                if names and not names & NOT_HPC:
                    pids.append(child)
    for pidfile in filter(None, os.environ.get("L4SI_HPC_PIDFILES", "").split(":")):
        try:
            with open(pidfile) as fh:
                pids.append(int(fh.read().strip()))
        except (OSError, ValueError):
            pass
    return sorted(set(pids)), root, stack


def all_stopped(pids):
    for pid in pids:
        for stat in glob.glob(f"/proc/{pid}/task/*/stat"):
            try:
                with open(stat) as fh:
                    state = fh.read().rsplit(")", 1)[1].split()[0]
            except (OSError, IndexError):
                continue
            if state not in ("T", "t"):
                return False
    return True


class SigStop:
    name = "sigstop"

    def freeze(self, pids):
        for pid in pids:
            try:
                os.kill(pid, signal.SIGSTOP)
            except ProcessLookupError:
                pass
        while not all_stopped(pids):
            time.sleep(0.0005)

    def thaw(self, pids):
        for pid in pids:
            try:
                os.kill(pid, signal.SIGCONT)
            except ProcessLookupError:
                pass


class CgroupFreeze:
    name = "cgroup"

    def __init__(self, parent):
        self.dir = os.path.join(parent, "l4si-hpc")

    def _events_frozen(self):
        with open(os.path.join(self.dir, "cgroup.events")) as fh:
            for line in fh:
                key, _, value = line.partition(" ")
                if key == "frozen":
                    return value.strip() == "1"
        return False

    def freeze(self, pids):
        os.makedirs(self.dir, exist_ok=True)
        for pid in pids:
            try:
                with open(os.path.join(self.dir, "cgroup.procs"), "w") as fh:
                    fh.write(str(pid))
            except ProcessLookupError:
                pass
        with open(os.path.join(self.dir, "cgroup.freeze"), "w") as fh:
            fh.write("1")
        while not self._events_frozen():
            time.sleep(0.0005)

    def thaw(self, pids):
        with open(os.path.join(self.dir, "cgroup.freeze"), "w") as fh:
            fh.write("0")


def freezer():
    method = os.environ.get("L4SI_FREEZE_METHOD", "auto")
    parent = os.environ.get("L4SI_FREEZE_CGROUP", "")
    usable = bool(parent) and os.access(os.path.join(parent, "cgroup.procs"), os.W_OK)
    if method == "cgroup" or (method == "auto" and usable):
        return CgroupFreeze(parent)
    return SigStop()


class Injector(Node):
    def __init__(self, log):
        super().__init__("l4si_fault_injector")
        self.log = log
        self.freezer = freezer()
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.create_subscription(HpcHeartbeat, "/si/in/heartbeat", self.on_heartbeat, qos)
        self.create_subscription(
            VelocityReport, "/vehicle/status/velocity_status", self.on_velocity, qos
        )
        self.heartbeat = None
        self.pids = []
        self.frozen_at = None
        self.standstill_since = None
        self.standstill_at = None
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", PORT))
        self.sock.setblocking(False)
        self.create_timer(0.005, self.poll)
        log.write("listening", port=PORT, method=self.freezer.name, thaw_after_s=THAW_AFTER_S)

    def on_heartbeat(self, msg):
        self.heartbeat = {
            "rx_wall": time.time(),
            "rx_mono": mono(),
            "sequence": int(msg.sequence),
            "stamp": msg.stamp.sec + msg.stamp.nanosec * 1e-9,
        }

    def on_velocity(self, msg):
        if self.frozen_at is None or self.standstill_at is not None:
            return
        now = mono()
        if abs(msg.longitudinal_velocity) < STANDSTILL_V:
            if self.standstill_since is None:
                self.standstill_since = now
            elif now - self.standstill_since >= STANDSTILL_HOLD_S:
                self.standstill_at = self.standstill_since
                self.log.write("standstill", since_t0_s=self.standstill_at - self.frozen_at)
        else:
            self.standstill_since = None

    def poll(self):
        while True:
            try:
                data, peer = self.sock.recvfrom(256)
            except BlockingIOError:
                break
            verb = data.decode(errors="replace").strip()
            self.log.write("trigger", verb=verb, peer=peer[0])
            if verb == "hpc-lost":
                self.freeze()
            elif verb == "clear":
                self.thaw("clear")
            else:
                self.log.write("unsupported", verb=verb)
        if self.frozen_at is not None:
            now = mono()
            if self.standstill_at is not None and now - self.standstill_at >= THAW_AFTER_S:
                self.thaw("standstill")
            elif now - self.frozen_at >= FREEZE_MAX_S:
                self.thaw("freeze_max")

    def freeze(self):
        if self.frozen_at is not None:
            return
        pids, root, stack = hpc_pids()
        if not pids:
            self.log.write("freeze_failed", reason="no HPC process found", stack=stack)
            return
        heartbeat = self.heartbeat
        t_req = mono()
        self.freezer.freeze(pids)
        self.frozen_at = mono()
        self.pids = pids
        record = {
            "method": self.freezer.name,
            "pids": len(pids),
            "ego_pilot_pid": root,
            "freeze_latency_s": self.frozen_at - t_req,
            "t0_mono": self.frozen_at,
        }
        if heartbeat:
            record["last_heartbeat"] = {
                **heartbeat,
                "age_at_t0_s": self.frozen_at - heartbeat["rx_mono"],
            }
        self.log.write("frozen", **record)

    def thaw(self, reason):
        if self.frozen_at is None:
            return
        self.freezer.thaw(self.pids)
        self.log.write("thawed", reason=reason, frozen_s=mono() - self.frozen_at)
        self.frozen_at = None


def main():
    log = EventLog("injector")
    rclpy.init(args=sys.argv)
    node = Injector(log)

    def stop(*_):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, stop)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    finally:
        node.thaw("injector_stopped")
        log.write("stopped")


if __name__ == "__main__":
    main()
