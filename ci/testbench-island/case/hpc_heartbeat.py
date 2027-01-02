# cspell:ignore caselog
"""HPC side: the heartbeat and capability the island supervises (design H7 and H2).

A stand-in for the HPC's own heartbeat node (HpcHeartbeat on /si/in/heartbeat, 100 Hz,
sequence +1 per message, self-test PASS) and its capability reporter (HpcCapability on
/si/in/capability, 10 Hz, every pipeline OK): N2 offers Autoware the autonomous mode only
while both arrive. It runs as part of the HPC, so the fault injector freezes it with
Autoware. With the link mutator in the run the heartbeat goes to L4SI_HEARTBEAT_TOPIC, the
mutator's source.
"""

import os
import sys

from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy

from autoware_safety_island_msgs.msg import HpcCapability
from autoware_safety_island_msgs.msg import HpcHeartbeat

TOPIC = os.environ.get("L4SI_HEARTBEAT_TOPIC", "/si/in/heartbeat")
CAPABILITY_TOPIC = "/si/in/capability"
PERIOD_S = 0.01
CAPABILITY_PERIOD_S = 0.1


class Heartbeat(Node):
    def __init__(self, log):
        super().__init__("l4si_hpc_heartbeat")
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.pub = self.create_publisher(HpcHeartbeat, TOPIC, qos)
        self.capability = self.create_publisher(HpcCapability, CAPABILITY_TOPIC, qos)
        self.seq = 0
        self.log = log
        self.create_timer(PERIOD_S, self.tick)
        self.create_timer(CAPABILITY_PERIOD_S, self.report)
        log.write("started", topic=TOPIC, period_s=PERIOD_S, capability_topic=CAPABILITY_TOPIC)

    def tick(self):
        msg = HpcHeartbeat()
        msg.stamp = self.get_clock().now().to_msg()
        msg.sequence = self.seq
        msg.self_test = HpcHeartbeat.SELF_TEST_PASS
        msg.self_test_fault_code = 0
        self.pub.publish(msg)
        self.seq = (self.seq + 1) & 0xFFFFFFFF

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
    log = EventLog("hpc_heartbeat")
    rclpy.init(args=sys.argv)
    node = Heartbeat(log)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    log.write("stopped", sequence=node.seq)


if __name__ == "__main__":
    main()
