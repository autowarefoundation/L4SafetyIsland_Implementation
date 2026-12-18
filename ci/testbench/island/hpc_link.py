"""HPC side of the island's link, for a run with the island in the loop.

A stand-in for the HPC's heartbeat node (design H7, 100 Hz, sequence +1 per message,
self-test PASS) and its capability reporter (H2, 10 Hz, every pipeline OK). The island's
N2 offers Autoware the autonomous mode only while both arrive. Without N1 in the image
it publishes them where N1 would: /si/verified/heartbeat and /si/verified/capability.
"""

import sys

import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy

from autoware_safety_island_msgs.msg import HpcCapability
from autoware_safety_island_msgs.msg import HpcHeartbeat

HEARTBEAT_TOPIC = "/si/verified/heartbeat"
CAPABILITY_TOPIC = "/si/verified/capability"
HEARTBEAT_PERIOD_S = 0.01
CAPABILITY_PERIOD_S = 0.1


class HpcLink(Node):
    def __init__(self):
        super().__init__("l4si_hpc_link")
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.heartbeat = self.create_publisher(HpcHeartbeat, HEARTBEAT_TOPIC, qos)
        self.capability = self.create_publisher(HpcCapability, CAPABILITY_TOPIC, qos)
        self.sequence = 0
        self.create_timer(HEARTBEAT_PERIOD_S, self.beat)
        self.create_timer(CAPABILITY_PERIOD_S, self.report)

    def beat(self):
        msg = HpcHeartbeat()
        msg.stamp = self.get_clock().now().to_msg()
        msg.sequence = self.sequence
        msg.self_test = HpcHeartbeat.SELF_TEST_PASS
        self.heartbeat.publish(msg)
        self.sequence = (self.sequence + 1) & 0xFFFFFFFF

    def report(self):
        msg = HpcCapability()
        msg.stamp = self.get_clock().now().to_msg()
        msg.perception_ok = True
        msg.localization_ok = True
        msg.planning_ok = True
        msg.pipeline_latency_margin = 0.0
        msg.confidence_floor = 1.0
        msg.self_test = HpcCapability.SELF_TEST_PASS
        self.capability.publish(msg)


def main():
    rclpy.init(args=sys.argv)
    node = HpcLink()
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass


if __name__ == "__main__":
    main()
