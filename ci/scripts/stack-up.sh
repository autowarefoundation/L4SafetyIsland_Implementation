#!/usr/bin/env bash
# cspell:ignore pgid setsid scensim zenoh zenohd
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Bring up the integration stack: CARLA's address checked, the scensim testbench staged
# and its assets fetched, the zenoh router for the ego (L4SI_RMW=zenoh), the safety island
# (L4SI_WITH_ISLAND=1), then scensim's stack in a process group of its own. Returns once
# the stack is started; sim-ready.sh waits for it and loads the town. The stack names no
# map: its pilots start on the first run's map, after that town is loaded, so no world
# load restarts them.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

# A fresh state and artifact directory: nothing of an earlier run in the same work tree.
rm -rf "$L4SI_STATE" "$L4SI_ARTIFACTS"
mkdir -p "$L4SI_WORK" "$L4SI_STATE" "$SCENSIM_CONFIG_HOME"
l4si_env

# scensim user settings for this run: where CARLA and the zenoh router are, and the
# staged testbench as a workspace (testbench.yaml's agent_config). CARLA is never started
# or stopped here.
cat >"$SCENSIM_CONFIG_HOME/host.yaml" <<YAML
carla: {host: $CARLA_HOST, port: $CARLA_PORT, start: external}
zenoh: {router: "$L4SI_ZENOH_ROUTER"}
workspaces: {l4si-testbench: "$L4SI_TESTBENCH"}
YAML

log "waiting for CARLA at $CARLA_HOST:$CARLA_PORT (up to ${CARLA_READY_TIMEOUT}s)"
wait_tcp "$CARLA_HOST" "$CARLA_PORT" "$CARLA_READY_TIMEOUT" ||
    die 3 "CARLA does not answer on $CARLA_HOST:$CARLA_PORT (is the carla service up?)"

# The testbench: a fresh copy each run, so a stale lock or link never leaks between jobs.
rm -rf "$L4SI_TESTBENCH"
mkdir -p "$L4SI_TESTBENCH"
cp -a "$L4SI_TESTBENCH_SRC/." "$L4SI_TESTBENCH/"
cd "$L4SI_TESTBENCH"
# A testbench's own staging step, if it has one (ci/testbench-island: its NDT settings).
if [ -x stage.sh ]; then
    log "staging: $L4SI_TESTBENCH/stage.sh"
    ./stage.sh || die 3 "the testbench's stage.sh failed"
fi
# The ego's RMW is L4SI_RMW: the staged testbench.yaml's `rmw:` line of the ego pilot.
rmw="$(l4si_scensim_rmw)"
sed -i "s/^    rmw: zenoh\$/    rmw: $rmw/" testbench.yaml
grep -q "^    rmw: $rmw\$" testbench.yaml || die 3 "testbench.yaml: no ego \`rmw:\` line to set to $rmw"
log "the ego's RMW: $L4SI_RMW"
log "fetching assets"
scensim assets fetch || die 3 "assets fetch failed"

if [ "$L4SI_ZENOH_START" = 1 ]; then
    # rmw_zenohd listens on tcp/[::]:7447; the ego and the island connect to it.
    endpoint="${L4SI_ZENOH_ROUTER#tcp/}"
    log "starting the zenoh router ($L4SI_ZENOH_ROUTER)"
    setsid ros2 run rmw_zenoh_cpp rmw_zenohd >"$L4SI_STATE/zenohd.log" 2>&1 </dev/null &
    echo $! >"$L4SI_STATE/zenohd.pid"
    wait_tcp "${endpoint%:*}" "${endpoint##*:}" 30 ||
        {
            tail -n 40 "$L4SI_STATE/zenohd.log" >&2
            die 2 "the zenoh router does not answer on $L4SI_ZENOH_ROUTER"
        }
fi

scensim project check || die 3 "project check failed"

if [ "$L4SI_WITH_ISLAND" = 1 ]; then
    "$(dirname "$0")/island-up.sh" || die 3 "the safety island did not start"
fi

log "starting the scensim stack (web UI $L4SI_WEB_ADDR)"
setsid play_launch launch --web-addr "$L4SI_WEB_ADDR" \
    scensim_launch scensim.launch.xml \
    >"$L4SI_STATE/stack.log" 2>&1 </dev/null &
echo $! >"$L4SI_STATE/stack.pid"
sleep 5
kill -0 "$(cat "$L4SI_STATE/stack.pid")" 2>/dev/null ||
    {
        tail -n 50 "$L4SI_STATE/stack.log" >&2
        die 2 "the stack exited at start"
    }
log "stack started (pgid $(cat "$L4SI_STATE/stack.pid")); log $L4SI_STATE/stack.log"
