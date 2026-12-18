#!/usr/bin/env bash
# cspell:ignore rosbag
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Gather what the run left into $L4SI_ARTIFACTS: the scensim summary (summary.csv, merged
# junit.xml), every run directory (result.json, timeline, judges, logs, rosbag where
# kept), the stack, router and island logs, the island's trace, the readiness steps'
# times (readiness.txt) and the versions that ran. Never fails the job by itself.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/lib.sh"
l4si_env

mkdir -p "$L4SI_ARTIFACTS"
cp /etc/l4si/versions "$L4SI_ARTIFACTS/versions.txt" 2>/dev/null || true
cp "$L4SI_STATE"/*.log "$L4SI_ARTIFACTS/" 2>/dev/null || true

# The island's trace: executor release and completion, actuator-command egress (#23).
# The island's boards have no trace backend yet (nano-ros #7073): until one writes
# the trace, the step says so in island-trace.txt and collects nothing.
if [ "$L4SI_WITH_ISLAND" = 1 ]; then
    trace="${L4SI_ISLAND_TRACE:-$L4SI_STATE/island-trace}"
    if [ -e "$trace" ]; then
        cp -r "$trace" "$L4SI_ARTIFACTS/island-trace" 2>/dev/null || true
        echo "collected $trace" >"$L4SI_ARTIFACTS/island-trace.txt"
    else
        echo "skipped: no trace backend yet (nano-ros #7073); no $trace" >"$L4SI_ARTIFACTS/island-trace.txt"
    fi
    sed 's/^/[l4si] island trace: /' "$L4SI_ARTIFACTS/island-trace.txt" >&2
fi

if [ -d "$L4SI_TESTBENCH" ]; then
    cd "$L4SI_TESTBENCH" || exit 0
    cp scensim.lock "$L4SI_ARTIFACTS/" 2>/dev/null || true
    scensim runs summary >"$L4SI_ARTIFACTS/summary.txt" 2>&1 || true
    scensim runs list >"$L4SI_ARTIFACTS/runs.txt" 2>&1 || true
    # runs/ links into the log root; copy the targets (-L), suites' tables beside them.
    if [ -e runs ]; then
        cp -rL runs "$L4SI_ARTIFACTS/runs" 2>/dev/null || true
    fi
    # scensim's log directory of this testbench: <logs>/<name>/{runs,suites,stacks}.
    logs_dir="${L4SI_LOGS:-/var/lib/l4si/logs}/$(basename "$L4SI_TESTBENCH")"
    # A suite's table and merged JUnit (its run links are the runs/ copied above).
    for t in "$logs_dir"/suites/*/summary.csv "$logs_dir"/suites/*/junit.xml; do
        [ -f "$t" ] || continue
        d="$L4SI_ARTIFACTS/suites/$(basename "$(dirname "$t")")"
        mkdir -p "$d" && cp "$t" "$d/"
    done
    # The stack's record and every process's log: what says why a stack never got ready.
    if [ -d "$logs_dir/stacks" ]; then
        cp -r "$logs_dir/stacks" "$L4SI_ARTIFACTS/stacks" 2>/dev/null || true
    fi
    # Each readiness step's time against its limit: sim-ready.sh's, then the runs'.
    {
        cat "$L4SI_STATE/readiness.log" 2>/dev/null
        for s in "$logs_dir"/stacks/*/; do
            [ -d "$s" ] && python3 "$here/readiness.py" "$s" config/agent.yaml "$L4SI_PILOT_TIMEOUT"
        done
    } >"$L4SI_ARTIFACTS/readiness.txt" 2>&1 || true
    sed 's/^/[l4si] readiness: /' "$L4SI_ARTIFACTS/readiness.txt" >&2
fi
du -sh "$L4SI_ARTIFACTS" 2>/dev/null | sed 's/^/[l4si] artifacts: /' >&2
exit 0
