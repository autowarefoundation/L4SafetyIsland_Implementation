#!/usr/bin/env bash
# cspell:ignore colcon DBUILD PIDFILE
# shellcheck disable=SC1091 # lib.sh is sourced by path
# The fault cases with the safety island in the loop (ci/testbench-island):
#   scenario.sh [suite]             default: suites/hpc_lost.yaml
#   L4SI_ISLAND_TARGET=host|board|external   the island's tier (island-up.sh; default host)
#   L4SI_ISLAND_TARGET=none         no island: Autoware whole, the vehicle gate alone between
#                                   it and the car (suites/no_island.yaml)
#   L4SI_LINK_MUTATION=...          the link mutator on the HPC heartbeat (case/link_mutator.py)
#   L4SI_ISLAND_IMAGE=host_demo_d1  demo D1's island (the host image and N17); qemu_r52_demo_d1
#                                   with L4SI_ISLAND_TARGET=qemu (case/README.md, "Demo D1")
#
# Builds the island's message package for the case's ROS processes, then the same up, run,
# collect, down as integration.sh, then the run page (report.md: verdict table, timeline)
# from the case's judges. Exit code: scensim's for the suite (0 passed, 1 failed, 2 error,
# 3 refused), except that a passed suite with a judge that did not pass is 1 (failed).
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export L4SI_TESTBENCH_SRC="${L4SI_TESTBENCH_SRC:-$(cd "$here/../testbench-island" && pwd)}"
source "$here/lib.sh"

suite="${1:-suites/hpc_lost.yaml}"
export L4SI_ISLAND_TARGET="${L4SI_ISLAND_TARGET:-host}"
if [ "$L4SI_ISLAND_TARGET" = none ]; then
    export L4SI_WITH_ISLAND=0
else
    export L4SI_WITH_ISLAND=1
fi
export L4SI_MSGS_WS="$L4SI_WORK/msgs-ws"
export L4SI_FAULT_TRIGGER="$L4SI_TESTBENCH/case/trigger.sh"
export L4SI_ISLAND_LOG="$L4SI_STATE/island.log"
export L4SI_ISLAND_NODES="$L4SI_STATE/island_nodes.txt"
# The island's camera runs from before the island (island-up.sh); the fault injector
# unplugs it by its pid file. The case's HPC heartbeat, frozen with the HPC, replaces
# island-up.sh's HPC link stand-in.
export L4SI_ISLAND_CAMERA="python3 $L4SI_TESTBENCH/case/camera.py"
export L4SI_CAMERA_PIDFILE="$L4SI_STATE/island-camera.pid"
export L4SI_HPC_LINK=0

mkdir -p "$L4SI_MSGS_WS"
log "building autoware_safety_island_msgs for the case's processes ($L4SI_MSGS_WS)"
(
    l4si_env
    cd "$L4SI_MSGS_WS" &&
        colcon build --base-paths "$L4SI_ROOT/src/autoware_safety_island_msgs" \
            --cmake-args -DBUILD_TESTING=OFF
) >"$L4SI_WORK/msgs-build.log" 2>&1 ||
    {
        tail -n 40 "$L4SI_WORK/msgs-build.log" >&2
        die 3 "the message package build failed"
    }

"$here/integration.sh" "$suite"
code=$?

report="$L4SI_ARTIFACTS/report.md"
python3 "$L4SI_TESTBENCH_SRC/case/report.py" "$L4SI_ARTIFACTS" >"$report"
judged=$?
cat "$report" >&2
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
    cat "$report" >>"$GITHUB_STEP_SUMMARY"
fi
if [ "$code" = 0 ] && [ "$judged" != 0 ]; then
    log "verdict: failed (a judge did not pass; report.md)"
    code=1
fi
exit "$code"
