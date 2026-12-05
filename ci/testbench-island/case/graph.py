"""Who publishes the island's outputs at the start of a run: island_graph.json.

The judges read it to tell "the island did not react" from "the island has no node that
could" (README.md, "Not available").
"""

import json
import os
import sys
import time

import rclpy
from rclpy.node import Node

TOPICS = [
    "/si/internal/fault_event",
    "/si/internal/fault_verdict",
    "/si/internal/island_mode",
    "/si/command/control_cmd",
    "/system/emergency/control_cmd",
    "/system/fail_safe/mrm_state",
    "/system/operation_mode/availability",
    "/si/in/heartbeat",
    "/si/verified/heartbeat",
]
SETTLE_S = 3.0


def main():
    rclpy.init(args=sys.argv)
    node = Node("l4si_graph_probe")
    deadline = time.monotonic() + SETTLE_S
    while time.monotonic() < deadline:
        rclpy.spin_once(node, timeout_sec=0.2)
    topics = {}
    for topic in TOPICS:
        topics[topic] = [
            f"{i.node_namespace.rstrip('/')}/{i.node_name}"
            for i in node.get_publishers_info_by_topic(topic)
        ]
    nodes = sorted(f"{ns.rstrip('/')}/{name}" for name, ns in node.get_node_names_and_namespaces())
    out = os.path.join(os.environ.get("SCENSIM_ATTACHMENT_DIR", "."), "island_graph.json")
    with open(out, "w") as fh:
        json.dump({"t_wall": time.time(), "publishers": topics, "nodes": nodes}, fh, indent=1)
    node.destroy_node()
    rclpy.shutdown()


if __name__ == "__main__":
    main()
