#!/usr/bin/env bash
# cspell:ignore pids selftest zenohd
# Self-test of the preflight graph check (graph.py) on a synthetic graph, in the stack
# image (ROS and Autoware sourced, rmw_zenoh), no stack needed:
#   docker compose -f ci/runner/compose.yaml run --rm --no-deps local \
#       bash /work/ci/testbench-island/case/graph_selftest.sh
# 1. An HPC and an island node both publish /system/fail_safe/mrm_state, and both serve
#    /system/operation_mode/change_operation_mode: the check must fail and name both.
# 2. Only the island serves it and an HPC node is its client: the check must pass.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
export RMW_IMPLEMENTATION=rmw_zenoh_cpp
export L4SI_ISLAND_NODES="$work/island_nodes.txt" SCENSIM_ATTACHMENT_DIR="$work"
printf '/island/island_i7\n/island/island_i17\n' >"$L4SI_ISLAND_NODES"

cat >"$work/fake.py" <<'EOF'
import sys

from autoware_adapi_v1_msgs.msg import MrmState
from autoware_system_msgs.srv import ChangeOperationMode
import rclpy
from rclpy.node import Node

rclpy.init()
node = Node(sys.argv[1], namespace=sys.argv[2])
service = "/system/operation_mode/change_operation_mode"
if "topic" in sys.argv[3:]:
    pub = node.create_publisher(MrmState, "/system/fail_safe/mrm_state", 1)
    node.create_timer(0.1, lambda: pub.publish(MrmState()))
if "service" in sys.argv[3:]:
    node.create_service(ChangeOperationMode, service, lambda req, res: res)
if "client" in sys.argv[3:]:
    node.create_client(ChangeOperationMode, service)
rclpy.spin(node)
EOF

pids=()
fake() {
    python3 "$work/fake.py" "$@" >/dev/null 2>&1 &
    pids+=("$!")
}
stop_fakes() {
    kill -KILL "${pids[@]}" 2>/dev/null
    wait "${pids[@]}" 2>/dev/null
    pids=()
}
check() {
    python3 "$here/graph.py" 2>/dev/null
    local code=$?
    python3 -c "import json, sys; d = json.load(open(sys.argv[1])); print(d['verdict'], d['collisions'])" \
        "$work/graph_check.json"
    return "$code"
}

ros2 run rmw_zenoh_cpp rmw_zenohd >/dev/null 2>&1 &
router=$!
sleep 2
failed=0

fake mrm_handler /system topic
fake autoware_operation_mode_transition_manager /control service
fake island_i7 /island topic
fake island_i17 /island service
fake operation_mode /adapi/node client
sleep 3
if check; then
    echo "FAIL: case 1 passed the check"
    failed=1
elif ! grep -q '"service": "/system/operation_mode/change_operation_mode"' "$work/graph_check.json" ||
    ! grep -q '"topic": "/system/fail_safe/mrm_state"' "$work/graph_check.json"; then
    echo "FAIL: case 1 did not name both collisions"
    failed=1
fi
stop_fakes

fake island_i17 /island service
fake operation_mode /adapi/node client
sleep 3
if ! check; then
    echo "FAIL: case 2 (an HPC client of an island service) failed the check"
    failed=1
fi
stop_fakes

kill -- "-$router" 2>/dev/null || kill "$router" 2>/dev/null
[ "$failed" = 0 ] && echo "graph check self-test: passed"
exit "$failed"
