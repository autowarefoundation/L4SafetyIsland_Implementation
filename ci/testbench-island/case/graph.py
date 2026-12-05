# cspell:ignore cli standin
"""Preflight graph check, once the stack, the island and the stand-ins are up.

Every node of the ego's graph is put on one side:

- island: the island image's nodes, by full name (island-up.sh lists them before the
  stack starts, in L4SI_ISLAND_NODES) and the island-side stand-ins;
- other: the simulated car and the test's own tools (the CARLA bridge, scensim's agent, the
  vehicle gate, the injector, the recorder, ROS tools);
- hpc: every other node (Autoware, and the HPC heartbeat stand-in).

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

ISLAND_STAND_INS = {
    "l4si_i1_standin",
    "l4si_i17_standin",
    "l4si_mrm_standin",
    "l4si_n2_standin",
}
HPC_STAND_INS = {"l4si_hpc_heartbeat"}
OTHER = {
    "acb_bridge",
    "vehicle_agent",
    "l4si_vehicle_gate",
    "l4si_fault_injector",
    "l4si_graph_probe",
    "rosbag2_recorder",
    "ego_ready",
}
OTHER_PREFIXES = ("_ros2cli", "l4si_", "launch_ros_")
INFRASTRUCTURE = {"/rosout", "/parameter_events"}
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
]
SETTLE_S = 6.0


def island_nodes():
    path = os.environ.get("L4SI_ISLAND_NODES", "")
    try:
        with open(path) as fh:
            return {line.strip() for line in fh if line.strip().startswith("/")}
    except OSError:
        return set()


def side(info, island):
    return side_of(fqn(info), info.node_name, island)


def side_of(owner, name, island):
    if owner in island or name in ISLAND_STAND_INS:
        return "island"
    if name in HPC_STAND_INS:
        return "hpc"
    if name in OTHER or name.startswith(OTHER_PREFIXES):
        return "other"
    return "hpc"


def fqn(info):
    return f"{info.node_namespace.rstrip('/')}/{info.node_name}"


def main():
    rclpy.init(args=sys.argv)
    node = Node("l4si_graph_probe")
    deadline = time.monotonic() + SETTLE_S
    while time.monotonic() < deadline:
        rclpy.spin_once(node, timeout_sec=0.2)
    island = island_nodes()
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
    publishers = {t: [fqn(i) for i in node.get_publishers_info_by_topic(t)] for t in ISLAND_TOPICS}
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
                "island_nodes": sorted(island | {f"/{n}" for n in ISLAND_STAND_INS}),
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
