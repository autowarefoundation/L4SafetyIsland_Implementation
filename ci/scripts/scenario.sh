#!/usr/bin/env bash
# cspell:ignore colcon DBUILD
# shellcheck disable=SC1091 # lib.sh is sourced by path
# One fault-case run with the safety island in the loop (ci/testbench-island):
#   scenario.sh [suite]             default: suites/hpc_loss.yaml
#   L4SI_ISLAND_TARGET=host|emulator|board   the island's tier (island-up.sh; default host)
#
# Builds the island's message package for the case's ROS processes, then the same up, run,
# collect, down as integration.sh, then the run page (report.md: verdict table, timeline)
# from the case's judges. Exit code: scensim's for the suite (0 passed, 1 failed, 2 error,
# 3 refused), except that a passed suite with a judge that did not pass is 1 (failed).
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export L4SI_TESTBENCH_SRC="${L4SI_TESTBENCH_SRC:-$(cd "$here/../testbench-island" && pwd)}"
source "$here/lib.sh"

suite="${1:-suites/hpc_loss.yaml}"
export L4SI_WITH_ISLAND=1
export L4SI_ISLAND_TARGET="${L4SI_ISLAND_TARGET:-host}"
export L4SI_MSGS_WS="$L4SI_WORK/msgs-ws"
export L4SI_FAULT_TRIGGER="$L4SI_TESTBENCH/case/trigger.sh"
export L4SI_ISLAND_LOG="$L4SI_STATE/island.log"
export L4SI_ISLAND_NODES="$L4SI_STATE/island_nodes.txt"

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
