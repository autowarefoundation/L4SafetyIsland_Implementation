#!/usr/bin/env bash
# cspell:ignore mcap PIDFILES pids standin
# scensim attachment `case`: started once the run's pilots are ready, before SSv2; stopped
# (SIGINT) after SSv2 ends, before the judges. Starts the case's processes on the ego's
# middleware and keeps their logs in $SCENSIM_ATTACHMENT_DIR (README.md):
#   HPC tier:     hpc_heartbeat.py (frozen with Autoware)
#   island tier:  command_standin.py (STAND-IN for I1), mrm_standin.py (for I6's and I7's
#                 idle outputs), transition_standin.py (for I17), availability_standin.py
#                 (for N2's availability), gateway_standin.py (for N1's pass-through),
#                 ego_standin.py (for N4's ego state), the island's console slice; none of
#                 them without the island (L4SI_ISLAND_TARGET=none). The island's camera
#                 (camera.py) runs from before the island starts (island-up.sh).
#   vehicle tier: vehicle_gate.py
#   link:         link_mutator.py on the HPC heartbeat, when L4SI_LINK_MUTATION is set
#   test:         priority.py (the ego pilot's processes to L4SI_HPC_NICE, first),
#                 injector.py, the HPC-side rosbag, graph.py (the preflight graph check:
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
with_island="${L4SI_WITH_ISLAND:-1}"
if [ "$with_island" = 1 ]; then
    echo "${L4SI_ISLAND_TARGET:-host}" >"$out/tier"
else
    echo none >"$out/tier"
fi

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
    /si/sensing/camera/image /si/internal/sensor_validity
    /si/internal/command_source/status /system/emergency/hazard_lights_cmd
    /system/mrm/emergency_stop/status /system/stop_mode/gear_cmd
    /si/ego/kinematic_state
    /si/command/control_cmd /si/command/gear_cmd /si/command/hazard_lights_cmd
    /vehicle/arbiter/control_cmd /vehicle/arbiter/gear_cmd /vehicle/arbiter/hazard_lights_cmd
    /vehicle/status/velocity_status /vehicle/status/control_mode
    /control/command/control_cmd /control/command/gear_cmd /control/command/hazard_lights_cmd
    /system/operation_mode/availability /system/fail_safe/mrm_state
    /system/emergency/control_cmd /api/operation_mode/state
    /system/operation_mode/state /autoware/engage
    /control/trajectory_follower/control_cmd
    /control/vehicle_cmd_gate/is_paused /control/vehicle_cmd_gate/is_start_requested
    /control/vehicle_cmd_gate/is_stopped /api/motion/state
    /vehicle/status/steering_status
    /control/trajectory_follower/longitudinal/diagnostic
    /planning/cooperate_status/start_planner
)

pids=()
start() {
    local name="$1"
    shift
    "$@" >"$out/$name.log" 2>&1 </dev/null &
    echo $! >"$out/$name.pid"
    pids+=("$!")
}

if [ -n "${L4SI_LINK_MUTATION:-}" ]; then
    export L4SI_HEARTBEAT_TOPIC=/l4si/hpc_link/si/in/heartbeat
    export L4SI_LINK_TOPICS="${L4SI_LINK_TOPICS:-$L4SI_HEARTBEAT_TOPIC>/si/in/heartbeat}"
    topics+=("$L4SI_HEARTBEAT_TOPIC")
fi

python3 "$here/priority.py" >"$out/priority.log" 2>&1
ros2 bag record -s mcap -o "$out/bag" "${topics[@]}" >"$out/recorder.log" 2>&1 </dev/null &
echo $! >"$out/recorder.pid"
start injector python3 "$here/injector.py"
start vehicle_gate python3 "$here/vehicle_gate.py"
if [ "$with_island" = 1 ]; then
    start command_standin python3 "$here/command_standin.py"
    start availability_standin python3 "$here/availability_standin.py"
    start mrm_standin python3 "$here/mrm_standin.py"
    start transition_standin python3 "$here/transition_standin.py"
    start gateway_standin python3 "$here/gateway_standin.py"
    start ego_standin python3 "$here/ego_standin.py"
fi
if [ -n "${L4SI_LINK_MUTATION:-}" ]; then
    start link_mutator python3 "$here/link_mutator.py"
fi
start hpc_heartbeat python3 "$here/hpc_heartbeat.py"

alive() {
    local p
    for p in "$@"; do
        kill -0 "$p" 2>/dev/null && return 0
    done
    return 1
}

# shellcheck disable=SC2329 # called by the trap and on a failed graph check
finish() {
    local code="${1:-0}"
    # The injector first: it thaws the HPC if it is still frozen.
    kill -TERM "$(cat "$out/injector.pid")" 2>/dev/null
    wait "$(cat "$out/injector.pid")" 2>/dev/null
    # rosbag2 closes its bag on SIGINT; the Python processes stop on SIGTERM.
    kill -INT "$(cat "$out/recorder.pid")" 2>/dev/null
    kill -TERM "${pids[@]}" 2>/dev/null
    # One that has not ended 5 s later (an rmw_zenoh session that does not close) is
    # killed; its log is written line by line.
    for _ in $(seq 50); do
        alive "${pids[@]}" || break
        sleep 0.1
    done
    kill -KILL "${pids[@]}" 2>/dev/null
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
