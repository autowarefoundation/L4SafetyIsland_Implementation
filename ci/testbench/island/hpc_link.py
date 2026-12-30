# cspell:ignore HBIQ
"""HPC side of the island's link, for a run with the island in the loop.

A stand-in for the HPC's heartbeat node (design H7, 100 Hz, sequence +1 per message,
self-test PASS) and its capability reporter (H2, 10 Hz, every pipeline OK). The island's
N2 offers Autoware the autonomous mode only while both arrive. The island takes them
only as SI-E2E companion frames (nano-ros `nros_rmw::companion`), so each message is
sent twice: on its topic, and framed on /si/e2e<topic> with the topic's Data ID
(the bringup's launch/interfaces.contract.yaml), as the preload library does for a
stock HPC node.
"""

import struct
import sys
import time
import zlib

import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from rclpy.serialization import serialize_message
from std_msgs.msg import UInt8MultiArray

from autoware_safety_island_msgs.msg import HpcCapability
from autoware_safety_island_msgs.msg import HpcHeartbeat

HEARTBEAT_TOPIC = "/si/in/heartbeat"
CAPABILITY_TOPIC = "/si/in/capability"
HEARTBEAT_PERIOD_S = 0.01
CAPABILITY_PERIOD_S = 0.1
HEARTBEAT_DATA_ID = 0x03
CAPABILITY_DATA_ID = 0x01
COMPANION_PREFIX = "/si/e2e"


class CompanionPublisher:
    """A topic's publisher and its companion frame's.

    The frame: data_id u16, counter u8, length u32, CLOCK_REALTIME ns u64 and CRC-32
    over those 15 bytes and the payload, big-endian, then the payload as rmw_serialize
    emits it.
    """

    def __init__(self, node, msg_type, topic, data_id, qos):
        self.plain = node.create_publisher(msg_type, topic, qos)
        self.framed = node.create_publisher(UInt8MultiArray, COMPANION_PREFIX + topic, qos)
        self.data_id = data_id
        self.counter = 0

    def publish(self, msg):
        self.plain.publish(msg)
        payload = serialize_message(msg)
        head = struct.pack(">HBIQ", self.data_id, self.counter, len(payload), time.time_ns())
        crc = zlib.crc32(head + payload) & 0xFFFFFFFF
        frame = UInt8MultiArray()
        frame.data = head + struct.pack(">I", crc) + payload
        self.framed.publish(frame)
        self.counter = (self.counter + 1) & 0xFF


class HpcLink(Node):
    def __init__(self):
        super().__init__("l4si_hpc_link")
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.heartbeat = CompanionPublisher(
            self, HpcHeartbeat, HEARTBEAT_TOPIC, HEARTBEAT_DATA_ID, qos
        )
        self.capability = CompanionPublisher(
            self, HpcCapability, CAPABILITY_TOPIC, CAPABILITY_DATA_ID, qos
        )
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
