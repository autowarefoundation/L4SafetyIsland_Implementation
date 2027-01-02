# cspell:ignore caselog standin Standin
"""Island side, STAND-IN: the island's own ego state until N4 is in the image.

In the design si_vehicle_state_estimator (N4) dead-reckons the ego from the chassis and
publishes it at 100 Hz (badge E) on /si/ego/kinematic_state and /si/ego/acceleration; I1
filters with it and I7 reads it. N4 is not in the deployment launch yet, so this process
publishes them from the car's speed (/vehicle/status/velocity_status, the CARLA bridge's):
speed and yaw rate as reported, the acceleration as the speed's slope over ACCEL_WINDOW_S,
no pose (zeros with N4's pre-reference variance, 1e6). It holds the newest report and
publishes at 100 Hz, as N4's timer does, so the bridge's own rate does not reach the
island. It stops publishing when the car's status is older than STALE_S, as N4 does
without a chassis status, and stands aside when the island image publishes the topic.
"""

import sys
import time

from autoware_vehicle_msgs.msg import VelocityReport
from caselog import EventLog
from geometry_msgs.msg import AccelWithCovarianceStamped
from nav_msgs.msg import Odometry
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy

STATE = "/si/ego/kinematic_state"
ACCEL = "/si/ego/acceleration"
PERIOD_S = 0.01
ACCEL_WINDOW_S = 0.2
STALE_S = 0.5
POSE_VARIANCE = 1e6
GRAPH_WAIT_S = 3.0


def slope(samples):
    """Return the speed's slope over (t, v) samples, first to last, or 0.0."""
    if len(samples) < 2 or samples[-1][0] - samples[0][0] <= 0.0:
        return 0.0
    return (samples[-1][1] - samples[0][1]) / (samples[-1][0] - samples[0][0])


class Standin(Node):
    def __init__(self, log):
        super().__init__("l4si_n4_standin")
        self.log = log
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.state = self.create_publisher(Odometry, STATE, qos)
        self.accel = self.create_publisher(AccelWithCovarianceStamped, ACCEL, qos)
        self.create_subscription(
            VelocityReport, "/vehicle/status/velocity_status", self.on_velocity, qos
        )
        self.report = None
        self.rx = None
        self.samples = []
        self.stale = True
        self.create_timer(PERIOD_S, self.tick)
        log.write("publishing", topics=[STATE, ACCEL], period_s=PERIOD_S)

    def on_velocity(self, msg):
        now = time.monotonic()
        self.report = msg
        self.rx = now
        self.samples.append((now, msg.longitudinal_velocity))
        while self.samples and now - self.samples[0][0] > ACCEL_WINDOW_S:
            self.samples.pop(0)

    def tick(self):
        stale = self.rx is None or time.monotonic() - self.rx > STALE_S
        if stale != self.stale:
            self.log.write("chassis", stale=stale)
            self.stale = stale
        if stale:
            return
        stamp = self.get_clock().now().to_msg()
        odom = Odometry()
        odom.header.stamp = stamp
        odom.header.frame_id = "map"
        odom.child_frame_id = "base_link"
        odom.pose.pose.orientation.w = 1.0
        for i in (0, 7, 14, 21, 28, 35):
            odom.pose.covariance[i] = POSE_VARIANCE
        odom.twist.twist.linear.x = self.report.longitudinal_velocity
        odom.twist.twist.linear.y = self.report.lateral_velocity
        odom.twist.twist.angular.z = self.report.heading_rate
        self.state.publish(odom)
        accel = AccelWithCovarianceStamped()
        accel.header.stamp = stamp
        accel.header.frame_id = "base_link"
        accel.accel.accel.linear.x = slope(self.samples)
        self.accel.publish(accel)


def island_publishes(node):
    deadline = time.monotonic() + GRAPH_WAIT_S
    while time.monotonic() < deadline:
        if node.count_publishers(STATE) > 0:
            return True
        rclpy.spin_once(node, timeout_sec=0.2)
    return False


def main():
    log = EventLog("ego_standin")
    rclpy.init(args=sys.argv)
    probe = Node("l4si_n4_standin_probe")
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
