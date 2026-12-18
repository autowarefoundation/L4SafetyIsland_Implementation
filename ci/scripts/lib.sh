# cspell:ignore pgid pidfile
# Shared by ci/scripts/*.sh (source it; bash). Settings come from the environment:
#
#   L4SI_WORK          work directory of this run (default: $L4SI_ROOT/build/integration)
#   L4SI_ARTIFACTS     where collect-artifacts.sh puts what a run leaves
#                      (default: $L4SI_WORK/artifacts)
#   L4SI_TESTBENCH_SRC the scensim testbench to run (default: ci/testbench)
#   CARLA_HOST/PORT    the CARLA server (default: carla:2000, the compose service)
#   L4SI_READY_TIMEOUT seconds the stack has to become ready, before its pilots start
#                      (default 300; observed about 5 s)
#   L4SI_PILOT_TIMEOUT seconds a run waits for its pilots' readiness (default 300;
#                      observed 26 to 31 s)
#   L4SI_WITH_ISLAND   1: start the safety island (host build) before the stack
#   L4SI_RMW           the HPC boundary's RMW, for the ego and the island alike: zenoh
#                      (default, rmw_zenoh_cpp) or cyclonedds (rmw_cyclonedds_cpp)
#   L4SI_ZENOH_ROUTER  the zenoh router the ego connects to (default: tcp/localhost:7447)
#   L4SI_ZENOH_START   1 (default on zenoh): start rmw_zenohd here; 0: the router is
#                      elsewhere, or the RMW is cyclonedds
#   L4SI_LOGS          scensim's log root, as in its host settings (default: /var/lib/l4si/logs)
#   L4SI_MAP           the town sim-ready.sh loads before the first run (default Town01)
#   L4SI_ENV           the environment script (default: /etc/l4si/env.sh, else ci/runner/env.sh)
#
# Exit codes, the same as `scensim run`: 0 passed, 1 a scenario failed, 2 the stack
# could not judge a run, 3 refused (bad input, no CARLA, missing asset).
# shellcheck shell=bash disable=SC1090,SC2034 # variables for the scripts that source this

L4SI_ROOT="${L4SI_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
L4SI_WORK="${L4SI_WORK:-$L4SI_ROOT/build/integration}"
L4SI_ARTIFACTS="${L4SI_ARTIFACTS:-$L4SI_WORK/artifacts}"
L4SI_TESTBENCH_SRC="${L4SI_TESTBENCH_SRC:-$L4SI_ROOT/ci/testbench}"
# The staged copy; its directory name is the testbench's name in scensim's log root.
L4SI_TESTBENCH="$L4SI_WORK/l4si"
L4SI_STATE="$L4SI_WORK/state"
L4SI_READY_TIMEOUT="${L4SI_READY_TIMEOUT:-300}"
L4SI_PILOT_TIMEOUT="${L4SI_PILOT_TIMEOUT:-300}"
L4SI_LOGS="${L4SI_LOGS:-/var/lib/l4si/logs}"
export L4SI_WITH_ISLAND="${L4SI_WITH_ISLAND:-0}"
# The island's nodes on the ego's graph, as island-up.sh found them (testbench island/graph.py).
export L4SI_ISLAND_NODES="$L4SI_STATE/island_nodes.txt"
L4SI_MAP="${L4SI_MAP:-Town01}"
L4SI_WEB_ADDR="${L4SI_WEB_ADDR:-127.0.0.1:8080}"
CARLA_HOST="${CARLA_HOST:-carla}"
CARLA_PORT="${CARLA_PORT:-2000}"
CARLA_READY_TIMEOUT="${CARLA_READY_TIMEOUT:-300}"
L4SI_RMW="${L4SI_RMW:-zenoh}"
L4SI_ZENOH_ROUTER="${L4SI_ZENOH_ROUTER:-tcp/localhost:7447}"
if [ "$L4SI_RMW" = zenoh ]; then
    L4SI_ZENOH_START="${L4SI_ZENOH_START:-1}"
else
    L4SI_ZENOH_START=0
fi

# scensim reads its user settings from here; one directory per work tree keeps runs apart.
export SCENSIM_CONFIG_HOME="$L4SI_STATE/scensim-config"

log() { printf '[l4si %s] %s\n' "$(date +%H:%M:%S)" "$*" >&2; }
die() {
    local code="$1"
    shift
    log "error: $*"
    exit "$code"
}

# The RMW as scensim's pilot key names it (testbench.yaml `rmw:`); exit 3 for any other.
l4si_scensim_rmw() {
    case "$L4SI_RMW" in
    zenoh) echo zenoh ;;
    cyclonedds) echo cyclone ;;
    *) die 3 "L4SI_RMW=$L4SI_RMW: zenoh or cyclonedds" ;;
    esac
}

# The bringup's image for the base id $1 on L4SI_RMW: the id itself when its RMW is
# L4SI_RMW, else <id>_<rmw>. Exit 3 when system.toml has no such image.
l4si_island_image() {
    python3 - "$L4SI_ROOT/src/autoware_safety_island_bringup/system.toml" "$1" "$L4SI_RMW" <<'PY'
import sys
from pathlib import Path
try:
    import tomllib
except ModuleNotFoundError:
    try:
        import tomli as tomllib
    except ModuleNotFoundError:
        import toml as tomllib
system = tomllib.loads(Path(sys.argv[1]).read_text())
base, rmw = sys.argv[2], sys.argv[3]
images = system.get("image", {})
for image_id in (base, f"{base}_{rmw}"):
    image = images.get(image_id)
    if image is not None and image.get("rmw", system["system"]["rmw"]) == rmw:
        print(image_id)
        sys.exit(0)
sys.exit(f"system.toml has no image {base} or {base}_{rmw} on rmw {rmw}")
PY
}

l4si_env() {
    local env="${L4SI_ENV:-}"
    if [ -z "$env" ]; then
        if [ -f /etc/l4si/env.sh ]; then env=/etc/l4si/env.sh; else env="$L4SI_ROOT/ci/runner/env.sh"; fi
    fi
    source "$env"
}

# Wait until host:port accepts a TCP connection; 0 when it does, 1 at the timeout.
wait_tcp() {
    local host="$1" port="$2" timeout="$3" t=0
    while ! (exec 3<>"/dev/tcp/$host/$port") 2>/dev/null; do
        [ "$t" -ge "$timeout" ] && return 1
        sleep 5
        t=$((t + 5))
    done
    return 0
}

# Stop a process group by its leader's pid file: SIGINT (play_launch shuts its tree
# down), then SIGTERM, then SIGKILL. Only that group: never anything by name.
stop_group() {
    local pidfile="$1" what="$2" pid
    [ -f "$pidfile" ] || return 0
    pid="$(cat "$pidfile")"
    if kill -0 "$pid" 2>/dev/null; then
        log "stopping $what (pgid $pid)"
        kill -INT -- "-$pid" 2>/dev/null || true
        for _ in $(seq 1 30); do
            kill -0 "$pid" 2>/dev/null || break
            sleep 1
        done
        if kill -0 "$pid" 2>/dev/null; then
            kill -TERM -- "-$pid" 2>/dev/null || true
            for _ in $(seq 1 10); do
                kill -0 "$pid" 2>/dev/null || break
                sleep 1
            done
        fi
        kill -KILL -- "-$pid" 2>/dev/null || true
    fi
    rm -f "$pidfile"
}
