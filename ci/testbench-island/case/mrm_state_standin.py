# cspell:ignore caselog standin Standin
"""Island side, STAND-IN: the island's MrmState until I7 is in the image.

In the design the island's mrm_handler (I7) publishes /system/fail_safe/mrm_state, and
Autoware's own mrm_handler is off in this testbench (testbench.yaml, l4si_exclude).
Autoware's vehicle_cmd_gate sends no command before it has an MrmState, so until I7 runs
in the island image this process publishes one: NORMAL with behavior NONE, always. It
never enters an MRM: the island's reaction to a fault is I7's and is judged as missing
while I7 is (README.md). It stands aside when the island image publishes the topic.
"""

import sys
import time

from autoware_adapi_v1_msgs.msg import MrmState
from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.parameter import Parameter
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy

TOPIC = "/system/fail_safe/mrm_state"
PERIOD_S = 0.1
GRAPH_WAIT_S = 3.0


class Standin(Node):
    def __init__(self, log):
        super().__init__(
            "l4si_i7_standin", parameter_overrides=[Parameter("use_sim_time", value=True)]
        )
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.pub = self.create_publisher(MrmState, TOPIC, qos)
        self.create_timer(PERIOD_S, self.tick)
        log.write("publishing", topic=TOPIC, state="NORMAL", behavior="NONE")

    def tick(self):
        msg = MrmState(state=MrmState.NORMAL, behavior=MrmState.NONE)
        msg.stamp = self.get_clock().now().to_msg()
        self.pub.publish(msg)


def island_publishes(node):
    deadline = time.monotonic() + GRAPH_WAIT_S
    while time.monotonic() < deadline:
        if node.count_publishers(TOPIC) > 0:
            return True
        rclpy.spin_once(node, timeout_sec=0.2)
    return False


def main():
    log = EventLog("mrm_state_standin")
    rclpy.init(args=sys.argv)
    probe = Node("l4si_i7_standin_probe")
    if island_publishes(probe):
        names = [i.node_name for i in probe.get_publishers_info_by_topic(TOPIC)]
        log.write("off", reason=f"{TOPIC} is published by {', '.join(names)}")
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
