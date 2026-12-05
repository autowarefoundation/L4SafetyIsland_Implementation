#!/usr/bin/env bash
# cspell:ignore mcap PIDFILES pids standin
# scensim attachment `case`: started once the run's pilots are ready, before SSv2; stopped
# (SIGINT) after SSv2 ends, before the judges. Starts the case's processes on the ego's
# middleware and keeps their logs in $SCENSIM_ATTACHMENT_DIR (README.md):
#   HPC tier:     hpc_heartbeat.py (frozen with Autoware)
#   island tier:  command_standin.py (STAND-IN for I1), mrm_standin.py (for I6's and I7's
#                 idle outputs), transition_standin.py (for I17), availability_standin.py (for N2's availability), the island's
#                 console slice
#   vehicle tier: vehicle_gate.py
#   test:         injector.py, the HPC-side rosbag, graph.py (the preflight graph check:
#                 a topic published by both the HPC and the island ends the run in error)
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="${SCENSIM_ATTACHMENT_DIR:?run by scensim as an attachment}"
mkdir -p "$out"

eval "$(scensim seat env ego)"
# shellcheck disable=SC1091
if [ -n "${L4SI_MSGS_WS:-}" ]; then
    set +u
    source "$L4SI_MSGS_WS/install/local_setup.bash"
    set -u
fi
export PYTHONPATH="$here${PYTHONPATH:+:$PYTHONPATH}"
export L4SI_HPC_PIDFILES="$out/hpc_heartbeat.pid"
echo "${L4SI_ISLAND_TARGET:-none}" >"$out/tier"

island_log="${L4SI_ISLAND_LOG:-}"
island_from=0
if [ -n "$island_log" ] && [ -f "$island_log" ]; then
    island_from="$(stat -c %s "$island_log")"
fi

topics=(
    /si/in/heartbeat
    /si/verified/heartbeat
    /si/internal/fault_event /si/internal/fault_verdict
    /si/internal/island_mode /si/internal/island_state
    /si/command/control_cmd /si/command/gear_cmd /si/command/hazard_lights_cmd
    /vehicle/arbiter/control_cmd /vehicle/arbiter/gear_cmd /vehicle/arbiter/hazard_lights_cmd
    /vehicle/status/velocity_status /vehicle/status/control_mode
    /control/command/control_cmd /control/command/gear_cmd /control/command/hazard_lights_cmd
    /system/operation_mode/availability /system/fail_safe/mrm_state
    /system/emergency/control_cmd /api/operation_mode/state
)

pids=()
start() {
    local name="$1"
    shift
    "$@" >"$out/$name.log" 2>&1 </dev/null &
    echo $! >"$out/$name.pid"
    pids+=("$!")
}

start recorder ros2 bag record -s mcap -o "$out/bag" "${topics[@]}"
start injector python3 "$here/injector.py"
start vehicle_gate python3 "$here/vehicle_gate.py"
start command_standin python3 "$here/command_standin.py"
start availability_standin python3 "$here/availability_standin.py"
start mrm_standin python3 "$here/mrm_standin.py"
start transition_standin python3 "$here/transition_standin.py"
start hpc_heartbeat python3 "$here/hpc_heartbeat.py"

# shellcheck disable=SC2329 # called by the trap and on a failed graph check
finish() {
    local code="${1:-0}"
    # The injector first: it thaws the HPC if it is still frozen.
    kill -INT "$(cat "$out/injector.pid")" 2>/dev/null
    wait "$(cat "$out/injector.pid")" 2>/dev/null
    kill -INT "${pids[@]}" 2>/dev/null
    wait
    if [ -n "$island_log" ] && [ -f "$island_log" ]; then
        tail -c "+$((island_from + 1))" "$island_log" >"$out/island.log"
    fi
    exit "$code"
}
trap finish INT TERM

if ! python3 "$here/graph.py" >"$out/graph.log" 2>&1; then
    cat "$out/graph.log" >&2
    finish 1
fi
wait
