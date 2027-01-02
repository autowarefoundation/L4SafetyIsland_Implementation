# cspell:ignore caselog DGRAM
"""Vehicle side: the gate between the island and the simulated car (the car's VCU input).

The CARLA bridge takes its commands on /vehicle/arbiter/* (launch/ego.launch.xml) and this
gate is the only publisher there. Its inputs are the island's outputs only, plus the car's
own status:

- the island's command on /si/command/* (I1's output in the design);
- the island's fail-safe state on /system/fail_safe/mrm_state (I7, under Autoware's name;
  Autoware's mrm_handler is off in this testbench, so only the island publishes it);
- the island's mode on /si/internal/island_mode (N3).

It never reads Autoware's /control/command/*.

- Closed until armed: it publishes nothing, whatever arrives on /si/command/*; the
  bridge's own command timeout (1.0 s, then 2.5 m/s^2 with hazards) holds the car.
- Arms once the car reports AUTONOMOUS and the island reports NORMAL (MrmState NORMAL) or
  ADS_ACTIVE (IslandMode), both held for ARM_HOLD_S, and only when every publisher of that
  state is on the island's side (sides.py): Autoware's own mrm_handler, in a run without
  the island, never opens it.
- Armed, it forwards /si/command/* to /vehicle/arbiter/* as they arrive.
- Armed, an island emergency (MrmState MRM_OPERATING, MRM_SUCCEEDED or MRM_FAILED with
  EMERGENCY_STOP, or an IslandMode MRM mode) latches the gate for the run: the island's
  control command passes restamped, hazards are on, and the gear is DRIVE until the island
  reports MRM_SUCCEEDED or MRM_COMPLETE, then PARK.
- When nothing arrives on /si/command/control_cmd, it publishes nothing: the bridge's
  command timeout is the last resort (RFC 5.3).
- The brake fault (the injector's `brake-ignored`, to 127.0.0.1:L4SI_GATE_PORT): for
  L4SI_BRAKE_IGNORE_S (4 s) the car does not brake. Every forwarded control command that
  decelerates goes to the car with acceleration 0, whatever the island asked; then the
  brake acts again. It stands for an actuator that does not track (design V1.0 sections
  3.1 B4 and 6.1, N9).
"""

import os
import socket
import sys
import time

from autoware_adapi_v1_msgs.msg import MrmState
from autoware_control_msgs.msg import Control
from autoware_vehicle_msgs.msg import ControlModeReport
from autoware_vehicle_msgs.msg import GearCommand
from autoware_vehicle_msgs.msg import HazardLightsCommand
from autoware_vehicle_msgs.msg import TurnIndicatorsCommand
from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.parameter import Parameter
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from sides import fqn
from sides import island_nodes
from sides import side

from autoware_safety_island_msgs.msg import IslandMode

ARM_HOLD_S = 3.0
FAULT_PORT = int(os.environ.get("L4SI_GATE_PORT", "47481"))
BRAKE_IGNORE_S = float(os.environ.get("L4SI_BRAKE_IGNORE_S", "4.0"))
SILENT_S = 0.3
MRM_STATE = "/system/fail_safe/mrm_state"
ISLAND_MODE = "/si/internal/island_mode"
MRM_MODES = {
    IslandMode.MODE_MRM_PREPARE,
    IslandMode.MODE_MRM_EXECUTE,
    IslandMode.MODE_MRM_COMPLETE,
    IslandMode.MODE_EMERGENCY_STOP,
    IslandMode.MODE_SAFE_STOP,
}
MRM_STATES = {MrmState.MRM_OPERATING, MrmState.MRM_SUCCEEDED, MrmState.MRM_FAILED}
COMMANDS = {
    "control_cmd": Control,
    "gear_cmd": GearCommand,
    "turn_indicators_cmd": TurnIndicatorsCommand,
    "hazard_lights_cmd": HazardLightsCommand,
}


class Gate(Node):
    def __init__(self, log):
        super().__init__(
            "l4si_vehicle_gate", parameter_overrides=[Parameter("use_sim_time", value=True)]
        )
        self.log = log
        self.island = island_nodes()
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.out = {
            n: self.create_publisher(t, f"/vehicle/arbiter/{n}", qos) for n, t in COMMANDS.items()
        }
        for name, typ in COMMANDS.items():
            self.create_subscription(
                typ, f"/si/command/{name}", lambda m, n=name: self.on_command(n, m), qos
            )
        self.create_subscription(IslandMode, ISLAND_MODE, self.on_mode, qos)
        self.create_subscription(MrmState, MRM_STATE, self.on_mrm, qos)
        self.create_subscription(
            ControlModeReport, "/vehicle/status/control_mode", self.on_control_mode, qos
        )
        self.island_mode = None
        self.mrm = None
        self.autonomous = False
        self.arm_since = None
        self.armed = False
        self.refused = set()
        self.latched = False
        self.parked = False
        self.first = set()
        self.held = {}
        self.forwarded = 0
        self.first_after_latch = False
        self.last_control = None
        self.control_silent = False
        self.brake_ignored_until = None
        self.brake_dropped = 0
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", FAULT_PORT))
        self.sock.setblocking(False)
        self.create_timer(0.1, self.tick)
        self.create_timer(0.01, self.poll_faults)
        log.write(
            "started",
            inputs="/si/command/*, /system/fail_safe/mrm_state, /si/internal/island_mode",
            island_nodes=sorted(self.island),
        )

    def on_command(self, name, msg):
        if not self.armed:
            if name not in self.held:
                self.log.write("held_while_closed", topic=name)
            self.held[name] = self.held.get(name, 0) + 1
            return
        if name not in self.first:
            self.first.add(name)
            self.log.write("first_forward", topic=name)
        if name == "control_cmd":
            self.apply_brake_fault(msg)
            now = time.monotonic()
            if self.control_silent:
                self.log.write("input_resumed", topic=name, silent_s=now - self.last_control)
            self.control_silent = False
            self.last_control = now
        if not self.latched:
            self.out[name].publish(msg)
            self.forwarded += 1
            return
        if name == "control_cmd":
            msg.stamp = self.get_clock().now().to_msg()
            self.out[name].publish(msg)
            self.forwarded += 1
            if not self.first_after_latch:
                self.first_after_latch = True
                self.log.write("first_forward_after_latch", topic=name)

    def poll_faults(self):
        while True:
            try:
                data, _peer = self.sock.recvfrom(256)
            except BlockingIOError:
                break
            verb = data.decode(errors="replace").strip()
            if verb == "brake-ignored" and self.brake_ignored_until is None:
                self.brake_ignored_until = time.monotonic() + BRAKE_IGNORE_S
                self.brake_dropped = 0
                self.log.write("brake_ignored", duration_s=BRAKE_IGNORE_S)
            else:
                self.log.write("fault_unsupported", verb=verb)
        if self.brake_ignored_until is not None and time.monotonic() >= self.brake_ignored_until:
            self.brake_ignored_until = None
            self.log.write("brake_restored", dropped=self.brake_dropped)

    def apply_brake_fault(self, msg):
        if self.brake_ignored_until is None or msg.longitudinal.acceleration >= 0.0:
            return
        if self.brake_dropped == 0:
            self.log.write("brake_dropped_first", requested=float(msg.longitudinal.acceleration))
        self.brake_dropped += 1
        msg.longitudinal.acceleration = 0.0

    def on_mode(self, msg):
        if msg.mode != self.island_mode:
            self.log.write("island_mode", mode=int(msg.mode))
        self.island_mode = msg.mode
        self.update(msg.mode in MRM_MODES, msg.mode == IslandMode.MODE_MRM_COMPLETE, "island_mode")

    def on_mrm(self, msg):
        state = (int(msg.state), int(msg.behavior))
        if state != self.mrm:
            self.log.write("mrm_state", state=state[0], behavior=state[1])
        self.mrm = state
        emergency = msg.state in MRM_STATES and msg.behavior == MrmState.EMERGENCY_STOP
        self.update(emergency, msg.state == MrmState.MRM_SUCCEEDED, "mrm_state")

    def update(self, emergency, done, source):
        if self.armed and not self.latched and emergency:
            self.latched = True
            self.log.write("latched", by=source)
        if self.latched and not self.parked and done:
            self.parked = True
            self.log.write("gear_park", by=source)

    def normal_from(self):
        """Return the topic on which the island reports NORMAL now, or None."""
        if self.mrm is not None and self.mrm[0] == MrmState.NORMAL:
            return MRM_STATE
        if self.island_mode == IslandMode.MODE_ADS_ACTIVE:
            return ISLAND_MODE
        return None

    def island_only(self, topic):
        others = [
            fqn(i)
            for i in self.get_publishers_info_by_topic(topic)
            if side(i, self.island) != "island"
        ]
        if others and topic not in self.refused:
            self.refused.add(topic)
            self.log.write("arm_refused", topic=topic, not_island=sorted(others))
        return not others

    def on_control_mode(self, msg):
        autonomous = msg.mode == ControlModeReport.AUTONOMOUS
        if autonomous != self.autonomous:
            self.log.write("control_mode", mode=int(msg.mode))
        self.autonomous = autonomous

    def tick(self):
        now = time.monotonic()
        if self.last_control is not None and not self.control_silent:
            if now - self.last_control > SILENT_S:
                self.control_silent = True
                self.log.write(
                    "input_silent", topic="control_cmd", last_input_age_s=now - self.last_control
                )
        if not self.armed:
            topic = self.normal_from()
            ready = self.autonomous and topic is not None and self.island_only(topic)
            if not ready:
                self.arm_since = None
            elif self.arm_since is None:
                self.arm_since = now
            elif now - self.arm_since >= ARM_HOLD_S:
                self.armed = True
                self.log.write("armed", hold_s=ARM_HOLD_S, normal_from=topic, held=self.held)
        if self.latched:
            stamp = self.get_clock().now().to_msg()
            gear = GearCommand(stamp=stamp)
            gear.command = GearCommand.PARK if self.parked else GearCommand.DRIVE
            self.out["gear_cmd"].publish(gear)
            hazards = HazardLightsCommand(stamp=stamp, command=HazardLightsCommand.ENABLE)
            self.out["hazard_lights_cmd"].publish(hazards)


def main():
    log = EventLog("vehicle_gate")
    rclpy.init(args=sys.argv)
    node = Gate(log)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    log.write(
        "stopped",
        armed=node.armed,
        latched=node.latched,
        forwarded=node.forwarded,
        held=node.held,
    )


if __name__ == "__main__":
    main()
