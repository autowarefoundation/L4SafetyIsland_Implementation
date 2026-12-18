# cspell:ignore caselog standin Standin
"""Island side, STAND-IN: the operation-mode transition manager until I17 is in the image.

The island owns autoware_operation_mode_transition_manager (design V1.0 section 4.1, I17,
the legacy path beside I18), and Autoware's own copy is off in this testbench
(testbench.yaml, l4si_exclude). Autoware engages through it: the ADAPI's operation_mode
node, which scensim's agent asks for AUTONOMOUS, calls
/system/operation_mode/change_operation_mode, and Autoware's vehicle_cmd_gate drives only
on its /system/operation_mode/state and /autoware/engage. Until I17 runs in the island
image, this process does that much:

- serves /system/operation_mode/change_operation_mode: STOP always; AUTONOMOUS when the
  island's availability (/system/operation_mode/availability) offers it, then asks the
  car for AUTONOMOUS on /control/control_mode_request; LOCAL and REMOTE refused (the
  island has neither yet);
- serves /system/operation_mode/change_autoware_control;
- publishes /system/operation_mode/state (in transition until the car reports
  AUTONOMOUS; Autoware control follows the car's control mode), /autoware/engage (true in
  AUTONOMOUS) and /control/gate_mode_cmd (AUTO).

As Autoware's manager does, it keeps AUTONOMOUS when the availability drops: stopping the
car is the MRM's job (I6, I7), not the transition manager's. It has none of Autoware's
engage checks (trajectory deviation, a stable command), and it stands aside when the
island image publishes /system/operation_mode/state.
"""

import sys
import time

from autoware_adapi_v1_msgs.msg import OperationModeState
from autoware_system_msgs.srv import ChangeAutowareControl
from autoware_system_msgs.srv import ChangeOperationMode
from autoware_vehicle_msgs.msg import ControlModeReport
from autoware_vehicle_msgs.msg import Engage
from autoware_vehicle_msgs.srv import ControlModeCommand
from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.parameter import Parameter
from rclpy.qos import DurabilityPolicy
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from tier4_control_msgs.msg import GateMode
from tier4_system_msgs.msg import OperationModeAvailability

STATE = "/system/operation_mode/state"
PERIOD_S = 0.1
GRAPH_WAIT_S = 3.0
NAMES = {1: "STOP", 2: "AUTONOMOUS", 3: "LOCAL", 4: "REMOTE"}


class Standin(Node):
    def __init__(self, log):
        super().__init__(
            "l4si_i17_standin", parameter_overrides=[Parameter("use_sim_time", value=True)]
        )
        self.log = log
        latched = QoSProfile(
            depth=1,
            reliability=ReliabilityPolicy.RELIABLE,
            durability=DurabilityPolicy.TRANSIENT_LOCAL,
        )
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.state_pub = self.create_publisher(OperationModeState, STATE, latched)
        self.engage_pub = self.create_publisher(Engage, "/autoware/engage", latched)
        self.gate_pub = self.create_publisher(GateMode, "/control/gate_mode_cmd", latched)
        self.create_subscription(
            OperationModeAvailability,
            "/system/operation_mode/availability",
            self.on_availability,
            qos,
        )
        self.create_subscription(
            ControlModeReport, "/vehicle/status/control_mode", self.on_control_mode, qos
        )
        self.create_service(
            ChangeOperationMode, "/system/operation_mode/change_operation_mode", self.on_change
        )
        self.create_service(
            ChangeAutowareControl,
            "/system/operation_mode/change_autoware_control",
            self.on_autoware_control,
        )
        self.vehicle = self.create_client(ControlModeCommand, "/control/control_mode_request")
        self.mode = OperationModeState.STOP
        self.in_transition = False
        self.autoware_control = True
        self.availability = None
        self.car_autonomous = None
        self.create_timer(PERIOD_S, self.publish)
        log.write("serving", state=STATE)

    def on_availability(self, msg):
        self.availability = msg

    def on_control_mode(self, msg):
        autonomous = msg.mode == ControlModeReport.AUTONOMOUS
        if autonomous != self.car_autonomous:
            self.log.write("car_control_mode", mode=int(msg.mode))
        self.car_autonomous = autonomous
        self.autoware_control = autonomous
        if self.in_transition and autonomous:
            self.in_transition = False
            self.log.write("transition_done", mode=NAMES.get(self.mode))
        self.publish()

    def available(self, mode):
        a = self.availability
        if mode == OperationModeState.STOP:
            return True
        if mode == OperationModeState.AUTONOMOUS:
            return a is not None and a.autonomous
        return False

    def on_change(self, request, response):
        mode = request.mode
        ok = self.available(mode)
        response.status.success = ok
        if not ok:
            response.status.code = response.status.UNKNOWN
            response.status.message = f"{NAMES.get(mode, mode)} is not available"
        self.log.write("change_operation_mode", requested=NAMES.get(mode, mode), accepted=ok)
        if ok and mode != self.mode:
            self.mode = mode
            if mode == OperationModeState.AUTONOMOUS:
                self.in_transition = not self.car_autonomous
                req = ControlModeCommand.Request(mode=ControlModeCommand.Request.AUTONOMOUS)
                req.stamp = self.get_clock().now().to_msg()
                if self.vehicle.service_is_ready():
                    self.vehicle.call_async(req)
            self.publish()
        return response

    def on_autoware_control(self, request, response):
        self.autoware_control = request.autoware_control
        response.status.success = True
        self.log.write("change_autoware_control", autoware_control=request.autoware_control)
        self.publish()
        return response

    def publish(self):
        stamp = self.get_clock().now().to_msg()
        a = self.availability
        state = OperationModeState(stamp=stamp, mode=self.mode)
        state.is_autoware_control_enabled = self.autoware_control
        state.is_in_transition = self.in_transition
        state.is_stop_mode_available = True
        state.is_autonomous_mode_available = a is not None and a.autonomous
        self.state_pub.publish(state)
        engage = self.mode == OperationModeState.AUTONOMOUS
        self.engage_pub.publish(Engage(stamp=stamp, engage=engage))
        self.gate_pub.publish(GateMode(data=GateMode.AUTO))


def island_publishes(node):
    deadline = time.monotonic() + GRAPH_WAIT_S
    while time.monotonic() < deadline:
        if node.count_publishers(STATE) > 0:
            return True
        rclpy.spin_once(node, timeout_sec=0.2)
    return False


def main():
    log = EventLog("transition_standin")
    rclpy.init(args=sys.argv)
    probe = Node("l4si_i17_standin_probe")
    if island_publishes(probe):
        names = [i.node_name for i in probe.get_publishers_info_by_topic(STATE)]
        log.write("off", reason=f"{STATE} is published by {', '.join(names)}")
        probe.destroy_node()
        rclpy.shutdown()
        return
    probe.destroy_node()
    node = Standin(log)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    log.write("stopped")


if __name__ == "__main__":
    main()
