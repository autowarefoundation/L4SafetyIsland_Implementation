# cspell:ignore caselog standin Standin
"""Island side, STAND-IN: the HPC supervisor's availability until N2 is in the image.

In the design the island's si_hpc_supervisor (N2) publishes the operation-mode availability
on /system/operation_mode/availability, and Autoware's own source of that topic (the
diagnostic graph's converter) is off in this testbench (testbench.yaml, l4si_exclude).
Until N2 runs in the island image, this process publishes it: `autonomous` while the HPC
heartbeat (/si/in/heartbeat) is fresh, `stop` and `emergency_stop` always (I5, I6), the
rest false, as N2's README states. No qualification window, no capability stream: those
are N2's. It stands aside when the island image publishes the topic itself.
"""

import sys
import time

from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.parameter import Parameter
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from tier4_system_msgs.msg import OperationModeAvailability

from autoware_safety_island_msgs.msg import HpcHeartbeat

TOPIC = "/system/operation_mode/availability"
PERIOD_S = 0.05
HEARTBEAT_TIMEOUT_S = 0.3
GRAPH_WAIT_S = 3.0


class Standin(Node):
    def __init__(self, log):
        super().__init__(
            "l4si_n2_standin", parameter_overrides=[Parameter("use_sim_time", value=True)]
        )
        self.log = log
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.pub = self.create_publisher(OperationModeAvailability, TOPIC, qos)
        self.create_subscription(HpcHeartbeat, "/si/in/heartbeat", self.on_heartbeat, qos)
        self.last = None
        self.autonomous = None
        self.create_timer(PERIOD_S, self.tick)
        log.write("publishing", topic=TOPIC, heartbeat_timeout_s=HEARTBEAT_TIMEOUT_S)

    def on_heartbeat(self, _msg):
        self.last = time.monotonic()

    def tick(self):
        autonomous = self.last is not None and time.monotonic() - self.last < HEARTBEAT_TIMEOUT_S
        if autonomous != self.autonomous:
            self.log.write("autonomous", available=autonomous)
            self.autonomous = autonomous
        msg = OperationModeAvailability()
        msg.stamp = self.get_clock().now().to_msg()
        msg.stop = True
        msg.emergency_stop = True
        msg.autonomous = autonomous
        self.pub.publish(msg)


def island_publishes(node):
    deadline = time.monotonic() + GRAPH_WAIT_S
    while time.monotonic() < deadline:
        if node.count_publishers(TOPIC) > 0:
            return True
        rclpy.spin_once(node, timeout_sec=0.2)
    return False


def main():
    log = EventLog("availability_standin")
    rclpy.init(args=sys.argv)
    probe = Node("l4si_n2_standin_probe")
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
