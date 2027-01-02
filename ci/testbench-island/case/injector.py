# cspell:ignore caselog datagram DGRAM gettime pidfile PIDFILES pids procs SIGCONT sigstop SIGSTOP
"""The fault injector: freezes the HPC (Autoware and the HPC heartbeat) and thaws it.

It listens on 127.0.0.1:L4SI_INJECTOR_PORT (UDP, one verb per datagram; trigger.sh sends
them for the scenario's CustomCommandActions):

- `hpc-lost`: freeze every HPC process. t0 is when the kernel reports them all frozen.
  The zenoh router, the CARLA bridge, scensim's agent and the island keep running.
- `hpc-restored`: thaw them.
- `camera-lost`: unplug the island's camera (camera.py, started by island-up.sh): SIGSTOP
  to the pid in L4SI_CAMERA_PIDFILE. Its t0 is when the process is stopped; the record
  names the last frame the injector received before it.
- `brake-ignored`: the car stops acting on the brake: passed on to the vehicle gate
  (127.0.0.1:L4SI_GATE_PORT), which drops every deceleration for L4SI_BRAKE_IGNORE_S.
- `fsi-soc-error`: the FSI line (design V1.0 section 8.5) asserted. No island image binds
  the line yet (N8's README), so the injector records the request and that nothing
  carries it (`fsi_not_bound`).

The scenario sends `hpc-lost` and `hpc-restored` in pairs. As a safety net it also thaws
after L4SI_FREEZE_MAX_S (120) and whenever it is stopped, so a scenario that ends early
never leaves Autoware frozen; the camera is plugged back in when it is stopped.

Freezing (L4SI_FREEZE_METHOD):
- `cgroup`: cgroup v2's cgroup.freeze on a child of the injector's own cgroup (or of
  L4SI_FREEZE_CGROUP); t0 when its cgroup.events reads `frozen 1`.
- `sigstop`: SIGSTOP to each process; t0 when every thread of every process is stopped.
- `auto` (default): cgroup when a writable cgroup v2 hierarchy is there, else sigstop. The
  `listening` record names the method and, for sigstop, why cgroup was not usable.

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

from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from sensor_msgs.msg import Image

from autoware_safety_island_msgs.msg import HpcHeartbeat

PORT = int(os.environ.get("L4SI_INJECTOR_PORT", "47480"))
GATE_PORT = int(os.environ.get("L4SI_GATE_PORT", "47481"))
CAMERA_TOPIC = "/si/sensing/camera/image"
FREEZE_MAX_S = float(os.environ.get("L4SI_FREEZE_MAX_S", "120"))
CGROUP_ROOT = "/sys/fs/cgroup"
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


def own_cgroup_v2():
    """Return the injector's own cgroup v2 directory, or (None, why not)."""
    if not os.path.exists(os.path.join(CGROUP_ROOT, "cgroup.controllers")):
        return None, f"{CGROUP_ROOT} is not a cgroup v2 hierarchy (cgroup v1 or hybrid host)"
    try:
        with open("/proc/self/cgroup") as fh:
            lines = [line.strip() for line in fh]
    except OSError as e:
        return None, f"/proc/self/cgroup: {e}"
    unified = [line[3:] for line in lines if line.startswith("0::")]
    if not unified:
        return None, "no cgroup v2 entry in /proc/self/cgroup"
    path = os.path.join(CGROUP_ROOT, unified[0].lstrip("/"))
    if not os.access(os.path.join(path, "cgroup.procs"), os.W_OK):
        return None, f"{path} is not writable (read-only mount or no delegation)"
    return path, None


def freezer():
    method = os.environ.get("L4SI_FREEZE_METHOD", "auto")
    parent = os.environ.get("L4SI_FREEZE_CGROUP", "")
    why = None
    if not parent:
        parent, why = own_cgroup_v2()
    elif not os.access(os.path.join(parent, "cgroup.procs"), os.W_OK):
        parent, why = None, f"L4SI_FREEZE_CGROUP={parent} is not writable"
    if method == "cgroup":
        if parent is None:
            raise SystemExit(f"L4SI_FREEZE_METHOD=cgroup: {why}")
        return CgroupFreeze(parent), None
    if method == "auto" and parent is not None:
        return CgroupFreeze(parent), None
    return SigStop(), why or f"L4SI_FREEZE_METHOD={method}"


class Injector(Node):
    def __init__(self, log):
        super().__init__("l4si_fault_injector")
        self.log = log
        self.freezer, why = freezer()
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.create_subscription(HpcHeartbeat, "/si/in/heartbeat", self.on_heartbeat, qos)
        self.create_subscription(Image, CAMERA_TOPIC, self.on_frame, qos)
        self.heartbeat = None
        self.frame = None
        self.camera_pid = None
        self.pids = []
        self.frozen_at = None
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", PORT))
        self.sock.setblocking(False)
        self.create_timer(0.005, self.poll)
        record = {"port": PORT, "method": self.freezer.name, "freeze_max_s": FREEZE_MAX_S}
        if why:
            record["cgroup_unusable"] = why
        log.write("listening", **record)

    def on_heartbeat(self, msg):
        self.heartbeat = {
            "rx_wall": time.time(),
            "rx_mono": mono(),
            "sequence": int(msg.sequence),
            "stamp": msg.stamp.sec + msg.stamp.nanosec * 1e-9,
        }

    def on_frame(self, msg):
        self.frame = {
            "rx_wall": time.time(),
            "rx_mono": mono(),
            "stamp": msg.header.stamp.sec + msg.header.stamp.nanosec * 1e-9,
        }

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
            elif verb == "hpc-restored":
                self.thaw("hpc-restored")
            elif verb == "camera-lost":
                self.unplug_camera()
            elif verb == "brake-ignored":
                self.sock.sendto(verb.encode(), ("127.0.0.1", GATE_PORT))
                self.log.write("passed_on", verb=verb, to="vehicle_gate", port=GATE_PORT)
            elif verb == "fsi-soc-error":
                self.log.write(
                    "fsi_not_bound",
                    reason="no island image binds the FSI SOC_ERROR line (N8's README)",
                )
            else:
                self.log.write("unsupported", verb=verb)
        if self.frozen_at is not None and mono() - self.frozen_at >= FREEZE_MAX_S:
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

    def unplug_camera(self):
        if self.camera_pid is not None:
            return
        path = os.environ.get("L4SI_CAMERA_PIDFILE", "")
        try:
            with open(path) as fh:
                pid = int(fh.read().strip())
        except (OSError, ValueError):
            self.log.write("camera_failed", reason=f"no camera pid in {path!r}")
            return
        frame = self.frame
        t_req = mono()
        SigStop().freeze([pid])
        t0 = mono()
        self.camera_pid = pid
        record = {"pid": pid, "stop_latency_s": t0 - t_req, "t0_mono": t0}
        if frame:
            record["last_frame"] = {**frame, "age_at_t0_s": t0 - frame["rx_mono"]}
        self.log.write("camera_lost", **record)

    def plug_camera(self, reason):
        if self.camera_pid is None:
            return
        SigStop().thaw([self.camera_pid])
        self.log.write("camera_restored", reason=reason, pid=self.camera_pid)
        self.camera_pid = None

    def thaw(self, reason):
        if self.frozen_at is None:
            return
        t_req = mono()
        self.freezer.thaw(self.pids)
        self.log.write(
            "thawed",
            reason=reason,
            method=self.freezer.name,
            frozen_s=t_req - self.frozen_at,
            t1_mono=t_req,
        )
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
        node.plug_camera("injector_stopped")
        log.write("stopped")


if __name__ == "__main__":
    main()
