# cspell:ignore caselog standin Standin
"""Island side, STAND-IN: the island's idle MRM outputs until I6 and I7 are in the image.

In the design the island's mrm_handler (I7) publishes /system/fail_safe/mrm_state and its
mrm_emergency_stop_operator (I6) /system/emergency/control_cmd; Autoware's own copies are
off in this testbench (testbench.yaml, l4si_exclude). Autoware cannot drive without them:
its vehicle_cmd_gate sends no command before an MrmState arrives, and its component state
monitor keeps Autoware INITIALIZING while /system/emergency/control_cmd is silent. Until
I6 and I7 run in the island image, this process publishes their idle outputs:

- /system/fail_safe/mrm_state: NORMAL, behavior NONE, always (I7);
- /system/emergency/control_cmd: a zero command, which Autoware applies only in an MRM
  (I6).

It never enters an MRM: the island's reaction to a fault is I6's and I7's, and the judges
count it missing while they are (README.md). Each topic is left alone when the island
image publishes it.
"""

import sys
import time

from autoware_adapi_v1_msgs.msg import MrmState
from autoware_control_msgs.msg import Control
from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.parameter import Parameter
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy

MRM_STATE = "/system/fail_safe/mrm_state"
EMERGENCY_CMD = "/system/emergency/control_cmd"
PERIOD_S = 0.1
GRAPH_WAIT_S = 3.0


class Standin(Node):
    def __init__(self, log, topics):
        super().__init__(
            "l4si_mrm_standin", parameter_overrides=[Parameter("use_sim_time", value=True)]
        )
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.state = (
            self.create_publisher(MrmState, MRM_STATE, qos) if MRM_STATE in topics else None
        )
        self.cmd = (
            self.create_publisher(Control, EMERGENCY_CMD, qos) if EMERGENCY_CMD in topics else None
        )
        self.create_timer(PERIOD_S, self.tick)
        log.write("publishing", topics=sorted(topics))

    def tick(self):
        stamp = self.get_clock().now().to_msg()
        if self.state:
            self.state.publish(MrmState(stamp=stamp, state=MrmState.NORMAL, behavior=MrmState.NONE))
        if self.cmd:
            msg = Control(stamp=stamp, control_time=stamp)
            msg.lateral.stamp = msg.longitudinal.stamp = stamp
            self.cmd.publish(msg)


def unpublished(node, topics):
    deadline = time.monotonic() + GRAPH_WAIT_S
    while time.monotonic() < deadline:
        rclpy.spin_once(node, timeout_sec=0.2)
    return {t for t in topics if node.count_publishers(t) == 0}


def main():
    log = EventLog("mrm_standin")
    rclpy.init(args=sys.argv)
    probe = Node("l4si_mrm_standin_probe")
    topics = unpublished(probe, [MRM_STATE, EMERGENCY_CMD])
    for t in sorted({MRM_STATE, EMERGENCY_CMD} - topics):
        names = [i.node_name for i in probe.get_publishers_info_by_topic(t)]
        log.write("off", topic=t, reason=f"published by {', '.join(names)}")
    probe.destroy_node()
    if not topics:
        rclpy.shutdown()
        return
    node = Standin(log, topics)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    log.write("stopped")


if __name__ == "__main__":
    main()
