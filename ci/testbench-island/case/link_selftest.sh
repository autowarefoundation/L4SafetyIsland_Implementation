#!/usr/bin/env bash
# cspell:ignore pids selftest zenohd
# Self-test of the link mutator (link_mutator.py) on the HPC heartbeat, in the stack image
# (ROS and Autoware sourced, rmw_zenoh), no stack needed:
#   docker compose -f ci/runner/compose.yaml run --rm --no-deps local \
#       bash /work/ci/testbench-island/case/link_selftest.sh [out_dir]
# An HPC-side talker sends L4SI_SELFTEST_COUNT (2000) HpcHeartbeat messages at 100 Hz on
# /l4si/hpc_link/si/in/heartbeat; the mutator relays them to /si/in/heartbeat with 10 %
# dropped, 10 % corrupted and 10 % delayed by 200 ms (L4SI_LINK_MUTATION); an island-side
# listener records what arrives. link_check.py then compares the three logs: every share
# near its setting, and each message the listener missed, found altered or found late is
# one the mutator dropped, corrupted or delayed, and no other.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
out="${1:-$(mktemp -d)}"
mkdir -p "$out"
export RMW_IMPLEMENTATION=rmw_zenoh_cpp SCENSIM_ATTACHMENT_DIR="$out"
export PYTHONPATH="$here${PYTHONPATH:+:$PYTHONPATH}"
export L4SI_LINK_MUTATION="${L4SI_LINK_MUTATION:-drop=0.1,corrupt=0.1,delay=0.1,delay_ms=200,seed=7}"
export L4SI_LINK_TOPICS="/l4si/hpc_link/si/in/heartbeat>/si/in/heartbeat"
count="${L4SI_SELFTEST_COUNT:-2000}"

ws="${L4SI_MSGS_WS:-$out/msgs-ws}"
if [ ! -f "$ws/install/local_setup.bash" ]; then
    mkdir -p "$ws"
    (cd "$ws" && colcon build --base-paths "$root/src/autoware_safety_island_msgs" \
        --cmake-args -DBUILD_TESTING=OFF) >"$out/msgs-build.log" 2>&1 || {
        tail -n 20 "$out/msgs-build.log" >&2
        echo "link self-test: the message package build failed" >&2
        exit 2
    }
fi
set +u
# shellcheck disable=SC1091
source "$ws/install/local_setup.bash"
set -u

ros2 run rmw_zenoh_cpp rmw_zenohd >"$out/zenohd.log" 2>&1 &
router=$!
sleep 2
python3 "$here/link_selftest.py" listen "$out/listener.jsonl" >"$out/listener.log" 2>&1 &
listener=$!
python3 "$here/link_mutator.py" >"$out/link_mutator.log" 2>&1 &
mutator=$!
sleep 3
python3 "$here/link_selftest.py" talk "$out/talker.jsonl" "$count" >"$out/talker.log" 2>&1
sleep 2
# Stop each; one that has not ended 5 s after SIGTERM (an rmw_zenoh session that does not
# close) is killed: its log is already written, line by line.
for p in "$mutator" "$listener" "$router"; do
    kill -TERM "$p" 2>/dev/null
    for _ in $(seq 50); do
        kill -0 "$p" 2>/dev/null || break
        sleep 0.1
    done
    kill -KILL "$p" 2>/dev/null
    wait "$p" 2>/dev/null
done

python3 "$here/link_selftest.py" check "$out"
code=$?
[ "$code" = 0 ] && echo "link mutator self-test: passed ($out)"
exit "$code"
