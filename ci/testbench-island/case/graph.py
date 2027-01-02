# cspell:ignore cli standin
"""Preflight graph check, once the stack, the island and the stand-ins are up.

Every node of the ego's graph is put on one side: the island, the HPC or neither
(sides.py).

A topic published from both the HPC and the island fails the check, and so does a service
served from both (a client on the other side is the interface, not a collision): the island keeps
Autoware's topic names for what it owns, so Autoware's own copy of that node must be off
(testbench.yaml, l4si_exclude). The check writes graph_check.json (the verdict and each
collision with both sides' publishers or servers) and island_graph.json (the publishers of the
island's topics, for the judges), and exits 1 on a collision, which ends the run in error
(the attachment is required).
"""

import json
import os
import sys
import time

import rclpy
from rclpy.node import Node
from sides import ISLAND_STAND_INS
from sides import fqn
from sides import island_nodes
from sides import side
from sides import side_of

# Topics every node may publish by design: the log, parameter events and the diagnostics
# the HPC's aggregator collects from both sides (N8 publishes its own there).
INFRASTRUCTURE = {"/rosout", "/parameter_events", "/diagnostics"}
# The island's outputs the judges read; island_graph.json lists their island-side publishers.
ISLAND_TOPICS = [
    "/si/internal/fault_event",
    "/si/internal/fault_verdict",
    "/si/internal/island_mode",
    "/si/command/control_cmd",
    "/system/emergency/control_cmd",
    "/system/fail_safe/mrm_state",
    "/system/operation_mode/availability",
    "/si/in/heartbeat",
    "/si/verified/heartbeat",
    "/si/command/gear_cmd",
    "/si/command/hazard_lights_cmd",
    "/si/internal/command_source/status",
]
SETTLE_S = 6.0


def main():
    rclpy.init(args=sys.argv)
    node = Node("l4si_graph_probe")
    deadline = time.monotonic() + SETTLE_S
    while time.monotonic() < deadline:
        rclpy.spin_once(node, timeout_sec=0.2)
    island = island_nodes()
    present = {name for name, _ns in node.get_node_names_and_namespaces()}
    collisions = []
    topics = sorted(t for t, _ in node.get_topic_names_and_types() if t not in INFRASTRUCTURE)
    for topic in topics:
        by_side = {}
        for info in node.get_publishers_info_by_topic(topic):
            by_side.setdefault(side(info, island), set()).add(fqn(info))
        if "hpc" in by_side and "island" in by_side:
            collisions.append(
                {
                    "topic": topic,
                    "hpc": sorted(by_side["hpc"]),
                    "island": sorted(by_side["island"]),
                }
            )
    services = {}
    for name, ns in node.get_node_names_and_namespaces():
        owner = f"{ns.rstrip('/')}/{name}"
        try:
            served = node.get_service_names_and_types_by_node(name, ns)
        except Exception:  # the node left the graph meanwhile
            continue
        for service, types in served:
            if any(t.startswith("rcl_interfaces/srv/") for t in types):
                continue
            services.setdefault(service, set()).add((owner, name))
    for service in sorted(services):
        by_side = {}
        for owner, name in services[service]:
            by_side.setdefault(side_of(owner, name, island), set()).add(owner)
        if "hpc" in by_side and "island" in by_side:
            collisions.append(
                {
                    "service": service,
                    "hpc": sorted(by_side["hpc"]),
                    "island": sorted(by_side["island"]),
                }
            )
    publishers = {
        t: sorted(
            fqn(i) for i in node.get_publishers_info_by_topic(t) if side(i, island) == "island"
        )
        for t in ISLAND_TOPICS
    }
    out = os.environ.get("SCENSIM_ATTACHMENT_DIR", ".")
    with open(os.path.join(out, "island_graph.json"), "w") as fh:
        json.dump({"t_wall": time.time(), "publishers": publishers}, fh, indent=1)
    verdict = "failed" if collisions else "passed"
    with open(os.path.join(out, "graph_check.json"), "w") as fh:
        json.dump(
            {
                "verdict": verdict,
                "t_wall": time.time(),
                "topics": len(topics),
                "services": len(services),
                "island_nodes": sorted(island | {f"/{n}" for n in ISLAND_STAND_INS & present}),
                "collisions": collisions,
            },
            fh,
            indent=1,
        )
    for c in collisions:
        what = f"topic {c['topic']} published" if "topic" in c else f"service {c['service']} served"
        print(
            f"graph check: {what} by the HPC ({', '.join(c['hpc'])}) "
            f"and the island ({', '.join(c['island'])})",
            file=sys.stderr,
        )
    node.destroy_node()
    rclpy.shutdown()
    return 1 if collisions else 0


if __name__ == "__main__":
    sys.exit(main())
