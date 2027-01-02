# cspell:ignore caselog standin Standin
"""Island side, STAND-IN: the safety gateway's pass-through until N1 is in the image.

In the design the island's si_safety_gateway (N1) verifies what the HPC sends and
republishes it under /si/verified/*: N2 reads the heartbeat and the capability there, and
I1's nominal source takes the HPC's gear, turn indicators and hazard lamps from there.
Until N1 runs in the island image, this process relays them unchanged, with none of N1's
checks (E2E, rates, plausibility):

    /si/in/heartbeat, /si/in/capability               (the HPC link, hpc_heartbeat.py)
    /control/command/{gear,turn_indicators,hazard_lights}_cmd   (Autoware's)

A pair whose destination the island image publishes itself is left alone. The HPC's side
freezes with the HPC, so after a freeze nothing reaches /si/verified/*, as through N1.
"""

import sys
import time

from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from rosidl_runtime_py.utilities import get_message

PAIRS = [
    ("/si/in/heartbeat", "/si/verified/heartbeat"),
    ("/si/in/capability", "/si/verified/capability"),
    ("/control/command/gear_cmd", "/si/verified/gear_cmd"),
    ("/control/command/turn_indicators_cmd", "/si/verified/turn_indicators_cmd"),
    ("/control/command/hazard_lights_cmd", "/si/verified/hazard_lights_cmd"),
]
GRAPH_WAIT_S = 3.0


class Standin(Node):
    def __init__(self, log, pairs):
        super().__init__("l4si_n1_standin")
        self.log = log
        self.qos = QoSProfile(depth=1, reliability=ReliabilityPolicy.RELIABLE)
        self.pending = list(pairs)
        self.relayed = {}
        self.create_timer(0.1, self.connect)
        log.write("relaying", pairs=[f"{s}>{d}" for s, d in pairs])

    def connect(self):
        if not self.pending:
            return
        types = dict(self.get_topic_names_and_types())
        for source, destination in list(self.pending):
            names = types.get(source)
            if not names:
                continue
            typ = get_message(names[0])
            pub = self.create_publisher(typ, destination, self.qos)
            self.create_subscription(
                typ,
                source,
                lambda data, p=pub, s=source: self.relay(p, s, data),
                self.qos,
                raw=True,
            )
            self.relayed[source] = 0
            self.pending.remove((source, destination))
            self.log.write("linked", source=source, destination=destination, type=names[0])

    def relay(self, pub, source, data):
        pub.publish(data)
        self.relayed[source] += 1


def island_owned(node, pairs):
    """Return the pairs whose destination nobody publishes yet, and the others'."""
    deadline = time.monotonic() + GRAPH_WAIT_S
    while time.monotonic() < deadline:
        rclpy.spin_once(node, timeout_sec=0.2)
    free, owned = [], {}
    for source, destination in pairs:
        names = [i.node_name for i in node.get_publishers_info_by_topic(destination)]
        if names:
            owned[destination] = names
        else:
            free.append((source, destination))
    return free, owned


def main():
    log = EventLog("gateway_standin")
    rclpy.init(args=sys.argv)
    probe = Node("l4si_n1_standin_probe")
    pairs, owned = island_owned(probe, PAIRS)
    probe.destroy_node()
    for destination, names in owned.items():
        log.write("off", topic=destination, reason=f"published by {', '.join(names)}")
    if not pairs:
        rclpy.shutdown()
        return
    node = Standin(log, pairs)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    log.write("stopped", relayed=node.relayed, unlinked=[s for s, _ in node.pending])


if __name__ == "__main__":
    main()
