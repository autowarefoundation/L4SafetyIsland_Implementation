# cspell:ignore standin
"""Which side of the rig a ROS node is on: the island, the HPC, or neither.

- island: the island image's nodes, by full name (island-up.sh lists them before the
  stack starts, in L4SI_ISLAND_NODES), and the island-side stand-ins;
- other: the simulated car and the test's own tools (the CARLA bridge, scensim's agent, the
  vehicle gate, the injector, the link mutator, the recorder, ROS tools);
- hpc: every other node (Autoware, and the HPC heartbeat stand-in).
"""

import os

ISLAND_STAND_INS = {
    "l4si_camera",
    "l4si_i1_standin",
    "l4si_i17_standin",
    "l4si_mrm_standin",
    "l4si_n1_standin",
    "l4si_n2_standin",
    "l4si_n4_standin",
}
HPC_STAND_INS = {"l4si_hpc_heartbeat"}
OTHER = {
    "acb_bridge",
    "vehicle_agent",
    "rosbag2_recorder",
    "ego_ready",
}
OTHER_PREFIXES = ("_ros2cli", "l4si_", "launch_ros_")


def island_nodes():
    path = os.environ.get("L4SI_ISLAND_NODES", "")
    try:
        with open(path) as fh:
            return {line.strip() for line in fh if line.strip().startswith("/")}
    except OSError:
        return set()


def fqn(info):
    return f"{info.node_namespace.rstrip('/')}/{info.node_name}"


def side_of(owner, name, island):
    if owner in island or name in ISLAND_STAND_INS:
        return "island"
    if name in HPC_STAND_INS:
        return "hpc"
    if name in OTHER or name.startswith(OTHER_PREFIXES):
        return "other"
    return "hpc"


def side(info, island):
    return side_of(fqn(info), info.node_name, island)
