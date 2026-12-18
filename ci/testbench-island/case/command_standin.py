# cspell:ignore caselog standin Standin
"""Island side, STAND-IN: the island's nominal command pass-through until I1 is ported.

In the design the island's control_command_gate (I1) publishes the island's command to the
vehicle interface on /si/command/*, choosing between the HPC's commands and the island's
own (stop, emergency). Until I1 runs in the island image, this process forwards Autoware's
/control/command/* to /si/command/* unchanged: the nominal half of I1 only, with no source
selection, no stop and no emergency. It belongs to the island tier (the fault injector
never freezes it), and it stands aside when the island image publishes
/si/command/control_cmd itself.
"""

import sys
import time

from autoware_control_msgs.msg import Control
from autoware_vehicle_msgs.msg import GearCommand
from autoware_vehicle_msgs.msg import HazardLightsCommand
from autoware_vehicle_msgs.msg import TurnIndicatorsCommand
from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy

TOPICS = {
    "control_cmd": Control,
    "gear_cmd": GearCommand,
    "turn_indicators_cmd": TurnIndicatorsCommand,
    "hazard_lights_cmd": HazardLightsCommand,
}
SILENT_S = 0.3
GRAPH_WAIT_S = 3.0


class Standin(Node):
    def __init__(self, log):
        super().__init__("l4si_i1_standin")
        self.log = log
        qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.pubs = {}
        self.last = {}
        self.silent = {}
        for name, typ in TOPICS.items():
            self.pubs[name] = self.create_publisher(typ, f"/si/command/{name}", qos)
            self.create_subscription(
                typ, f"/control/command/{name}", lambda m, n=name: self.forward(n, m), qos
            )
        self.create_timer(0.05, self.watch)
        log.write("forwarding", inputs="/control/command/*", outputs="/si/command/*")

    def forward(self, name, msg):
        self.pubs[name].publish(msg)
        now = time.monotonic()
        if name not in self.last:
            self.log.write("first_forward", topic=name)
        elif self.silent.get(name):
            self.log.write("input_resumed", topic=name, silent_s=now - self.last[name])
        self.silent[name] = False
        self.last[name] = now

    def watch(self):
        now = time.monotonic()
        for name, t in self.last.items():
            if not self.silent.get(name) and now - t > SILENT_S:
                self.silent[name] = True
                self.log.write("input_silent", topic=name, last_input_age_s=now - t)


def island_publishes(node):
    deadline = time.monotonic() + GRAPH_WAIT_S
    while time.monotonic() < deadline:
        if node.count_publishers("/si/command/control_cmd") > 0:
            return True
        rclpy.spin_once(node, timeout_sec=0.2)
    return False


def main():
    log = EventLog("command_standin")
    rclpy.init(args=sys.argv)
    probe = Node("l4si_i1_standin_probe")
    if island_publishes(probe):
        log.write("off", reason="the island publishes /si/command/control_cmd")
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
