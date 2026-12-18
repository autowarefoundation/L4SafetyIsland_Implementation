"""Graph preflight of a run with the island in the loop: one owner per topic and service.

The island keeps Autoware's names for what it owns, and Autoware's own copies of those
nodes are left off (testbench.yaml, l4si_island_owned). Every node of the ego's graph is
put on one side: the island (the nodes island-up.sh found on the graph before the stack
started, L4SI_ISLAND_NODES), the test's own tools (`l4si_*`, ROS tools, the simulated car
and agent) or the HPC (every other node). A topic with publishers on both the HPC and the
island fails the check, and so does a service with servers on both. It writes
graph_check.json and exits 1 on a collision.
"""

import json
import os
import sys
import time

import rclpy
from rclpy.node import Node

# Published by every node by design: the log, parameter events, the diagnostics.
INFRASTRUCTURE = {"/rosout", "/parameter_events", "/diagnostics"}
OTHER = {"acb_bridge", "vehicle_agent", "rosbag2_recorder", "ego_ready"}
OTHER_PREFIXES = ("_ros2cli", "l4si_", "launch_ros_")
SETTLE_S = 6.0


def island_nodes():
    try:
        with open(os.environ["L4SI_ISLAND_NODES"]) as fh:
            return {line.strip() for line in fh if line.strip().startswith("/")}
    except (KeyError, OSError):
        return set()


def side(owner, name, island):
    if owner in island:
        return "island"
    if name in OTHER or name.startswith(OTHER_PREFIXES):
        return "other"
    return "hpc"


def fqn(namespace, name):
    return f"{namespace.rstrip('/')}/{name}"


def collide(what, kind, owners, island):
    by_side = {}
    for owner, name in owners:
        by_side.setdefault(side(owner, name, island), set()).add(owner)
    if "hpc" in by_side and "island" in by_side:
        return {kind: what, "hpc": sorted(by_side["hpc"]), "island": sorted(by_side["island"])}
    return None


def main():
    island = island_nodes()
    if not island:
        print("graph check: no island nodes (L4SI_ISLAND_NODES)", file=sys.stderr)
        return 1
    rclpy.init(args=sys.argv)
    node = Node("l4si_graph_probe")
    deadline = time.monotonic() + SETTLE_S
    while time.monotonic() < deadline:
        rclpy.spin_once(node, timeout_sec=0.2)
    collisions = []
    topics = sorted(t for t, _ in node.get_topic_names_and_types() if t not in INFRASTRUCTURE)
    for topic in topics:
        owners = {
            (fqn(i.node_namespace, i.node_name), i.node_name)
            for i in node.get_publishers_info_by_topic(topic)
        }
        c = collide(topic, "topic", owners, island)
        if c:
            collisions.append(c)
    services = {}
    for name, ns in node.get_node_names_and_namespaces():
        try:
            served = node.get_service_names_and_types_by_node(name, ns)
        except Exception:  # the node left the graph meanwhile
            continue
        for service, types in served:
            if not any(t.startswith("rcl_interfaces/srv/") for t in types):
                services.setdefault(service, set()).add((fqn(ns, name), name))
    for service in sorted(services):
        c = collide(service, "service", services[service], island)
        if c:
            collisions.append(c)
    present = {fqn(ns, name) for name, ns in node.get_node_names_and_namespaces()}
    verdict = "failed" if collisions else "passed"
    out = os.environ.get("SCENSIM_ATTACHMENT_DIR", ".")
    with open(os.path.join(out, "graph_check.json"), "w") as fh:
        json.dump(
            {
                "verdict": verdict,
                "t_wall": time.time(),
                "topics": len(topics),
                "services": len(services),
                "island_nodes": sorted(island),
                "island_nodes_missing": sorted(island - present),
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
    print(f"graph check: {verdict}, {len(topics)} topics, {len(services)} services")
    node.destroy_node()
    rclpy.shutdown()
    return 1 if collisions else 0


if __name__ == "__main__":
    sys.exit(main())
