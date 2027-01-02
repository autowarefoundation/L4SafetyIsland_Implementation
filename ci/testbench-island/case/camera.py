# cspell:ignore caselog mono PIDFILE urandom
"""Island side: the island's forward camera (A10), a stand-in for its ingest (WP1).

N17 (si_sensor_health) watches /si/sensing/camera/image and declares the blackout that
triggers B4 when no good frame arrives within its debounce (200 ms). This process is the
camera: 16 x 16 mono8 frames (256 bytes, inside the 768-byte Image bound the island's
codegen sets) at the contract's 10 Hz, mid-grey with sensor noise, so no frame reads as
black, saturated or frozen.

island-up.sh starts it before the island, when L4SI_ISLAND_CAMERA names it, so N17 sees
frames from its first step: a camera that sends none within the debounce from boot is a
blackout for the drive cycle. The fault injector unplugs it (`camera-lost`: SIGSTOP by its
pid file, L4SI_CAMERA_PIDFILE).
"""

import os
import sys

from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from sensor_msgs.msg import Image

TOPIC = "/si/sensing/camera/image"
PERIOD_S = 0.1
SIZE = 16
MEAN = 128
NOISE = 32


def frame_bytes(noise):
    """Return one mono8 frame: MEAN plus noise in [-NOISE/2, NOISE/2), per pixel."""
    return bytes(MEAN - NOISE // 2 + (b % NOISE) for b in noise)


class Camera(Node):
    def __init__(self, log):
        super().__init__("l4si_camera")
        self.log = log
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.pub = self.create_publisher(Image, TOPIC, qos)
        self.frames = 0
        self.create_timer(PERIOD_S, self.tick)
        log.write("started", topic=TOPIC, period_s=PERIOD_S, size=SIZE)

    def tick(self):
        msg = Image()
        msg.header.stamp = self.get_clock().now().to_msg()
        msg.header.frame_id = "camera"
        msg.height = SIZE
        msg.width = SIZE
        msg.encoding = "mono8"
        msg.step = SIZE
        msg.data = frame_bytes(os.urandom(SIZE * SIZE))
        self.pub.publish(msg)
        self.frames += 1


def main():
    log = EventLog("camera")
    rclpy.init(args=sys.argv)
    node = Camera(log)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    log.write("stopped", frames=node.frames)


if __name__ == "__main__":
    main()
