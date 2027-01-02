#!/usr/bin/env bash
# cspell:ignore scensim setsid tomli tomllib zenoh
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Start the safety island next to the stack (L4SI_WITH_ISLAND=1), through the nros CLI.
#
# The island joins the ego's middleware (zenoh, the job's router, the ego pilot's domain),
# so it sees Autoware's topics as a separate ECU would.
#
#   L4SI_ISLAND_TARGET  host (default)  `nros run` of the bringup's host image: a Linux process
#                       qemu            the Cortex-R52 image L4SI_ISLAND_IMAGE in QEMU (`nros run
#                                       --router none`): the guest reaches the job's zenoh router
#                                       through QEMU's user network (10.0.2.2:7447)
#                       board           `nros flash --monitor` on the S32Z2 EVB (not wired:
#                                       refused, exit 3); hil is the same
#                       external        an island another repository builds: it brings its
#                                       own L4SI_ISLAND_CMD (and L4SI_ISLAND_BUILD, if any),
#                                       its own middleware and HPC side, so the zenoh graph
#                                       listing and the HPC link stand-in are skipped
#   L4SI_ISLAND_IMAGE   the image of system.toml (default: host; qemu_r52 for qemu)
#   L4SI_ISLAND_BUILD   the build command (default: `nros build <image>`, for qemu after
#                       nros setup and census; `true` runs the image as built, `nros run`
#                       still rebuilds a stale one)
#   L4SI_ISLAND_READY   a console text that says the image is up (default: nano-ros's
#                       `session open`)
#   L4SI_ISLAND_READY_TIMEOUT  seconds to wait for it (default 300, the build included)
#   L4SI_NROS           the nros CLI (default: nros on PATH)
#   L4SI_ISLAND_CAMERA  a command that is the island's camera (the fault cases': case/camera.py),
#                       started before the island so a camera watcher in the image sees
#                       frames from its first step; its pid is $L4SI_STATE/island-camera.pid
#   L4SI_HPC_LINK       0: no HPC link stand-in (the fault cases bring their own, frozen with
#                       the HPC); default 1
#
# The island runs in the background and is stopped by island-down.sh (SIGINT to its process
# group; `nros run` stops the image). Its console is $L4SI_STATE/island.log; the nodes it
# put on the graph are $L4SI_STATE/island_nodes.txt.
set -euo pipefail
source "$(dirname "$0")/lib.sh"
l4si_env

target="${L4SI_ISLAND_TARGET:-host}"
ready="${L4SI_ISLAND_READY:-session open}"
ready_timeout="${L4SI_ISLAND_READY_TIMEOUT:-300}"
nros_bin="${L4SI_NROS:-nros}"
ready_file="$L4SI_STATE/island.ready"
rm -f "$ready_file"

case "$target" in
host)
    image="${L4SI_ISLAND_IMAGE:-host}"
    build="${L4SI_ISLAND_BUILD:-$nros_bin build $image}"
    cmd="$nros_bin run $image --router $L4SI_ZENOH_ROUTER --ready-expect '$ready' --ready-file $ready_file --timeout $ready_timeout"
    ;;
qemu)
    image="autoware_safety_island_bringup:${L4SI_ISLAND_IMAGE:-qemu_r52}"
    board="$(
        python3 - "$L4SI_ROOT/src/autoware_safety_island_bringup/system.toml" "${image#*:}" <<'PY'
import sys
from pathlib import Path
try:
    import tomllib
except ModuleNotFoundError:
    try:
        import tomli as tomllib
    except ModuleNotFoundError:
        import toml as tomllib
print(tomllib.loads(Path(sys.argv[1]).read_text())["image"][sys.argv[2]]["board"])
PY
    )" || die 3 "no [image.${image#*:}] in the bringup's system.toml"
    build="${L4SI_ISLAND_BUILD:-$nros_bin setup linux && $nros_bin setup $board && $nros_bin configure --census $image && $nros_bin build $image}"
    cmd="$nros_bin run --workspace $L4SI_ROOT $image --router none --ready-expect '$ready' --ready-file $ready_file --timeout $ready_timeout"
    ;;
board | hil)
    die 3 "L4SI_ISLAND_TARGET=$target: needs the S32Z2 EVB on this runner and nano-ros's s32z270 [board.flash] and [board.console] entries (\`nros flash --monitor s32z2\`); neither exists yet"
    ;;
external)
    [ -n "${L4SI_ISLAND_CMD:-}" ] || die 3 "L4SI_ISLAND_TARGET=external needs L4SI_ISLAND_CMD"
    build="${L4SI_ISLAND_BUILD:-true}"
    cmd="$L4SI_ISLAND_CMD"
    ;;
*) die 3 "unknown L4SI_ISLAND_TARGET=$target (host, qemu, board, external)" ;;
esac

if [ -n "${L4SI_ISLAND_CAMERA:-}" ]; then
    log "starting the island's camera: $L4SI_ISLAND_CAMERA"
    (cd "$L4SI_STATE" && RMW_IMPLEMENTATION=rmw_zenoh_cpp ROS_DOMAIN_ID="${L4SI_ISLAND_DOMAIN:-0}" \
        ZENOH_CONFIG_OVERRIDE="connect/endpoints=[\"$L4SI_ZENOH_ROUTER\"]" \
        exec setsid bash -c "exec $L4SI_ISLAND_CAMERA") >"$L4SI_STATE/island-camera.log" 2>&1 </dev/null &
    echo $! >"$L4SI_STATE/island-camera.pid"
fi

log "building the island ($target): $build"
(cd "$L4SI_ROOT" && bash -c "$build") >"$L4SI_STATE/island-build.log" 2>&1 ||
    {
        tail -n 40 "$L4SI_STATE/island-build.log" >&2
        die 3 "the island build failed"
    }

# The ego's middleware, as `scensim seat env ego` gives it once the stack runs (the island
# starts first): rmw_zenoh, the job's router, the bringup's domain (system.toml, [system]
# domain_id, which is also the ego pilot's in the testbenches).
export RMW_IMPLEMENTATION=rmw_zenoh_cpp ROS_DOMAIN_ID="${L4SI_ISLAND_DOMAIN:-0}"
export ZENOH_CONFIG_OVERRIDE="connect/endpoints=[\"$L4SI_ZENOH_ROUTER\"]"
log "starting the island: $cmd ($RMW_IMPLEMENTATION, ROS_DOMAIN_ID=$ROS_DOMAIN_ID)"
(cd "$L4SI_ROOT" && L4SI_STATE="$L4SI_STATE" exec setsid bash -c "exec $cmd") \
    >"$L4SI_STATE/island.log" 2>&1 </dev/null &
echo $! >"$L4SI_STATE/island.pid"

# `nros run --ready-file` writes the file when the ready text appears; an external island
# says it is up by its console line.
t=0
until [ -f "$ready_file" ] || { [ "$target" = external ] && grep -qF -- "$ready" "$L4SI_STATE/island.log"; }; do
    if ! kill -0 "$(cat "$L4SI_STATE/island.pid")" 2>/dev/null; then
        tail -n 40 "$L4SI_STATE/island.log" >&2
        die 3 "the island exited before it was ready ($ready)"
    fi
    if [ "$t" -ge "$((ready_timeout * 10))" ]; then
        tail -n 40 "$L4SI_STATE/island.log" >&2
        die 3 "the island was not ready ($ready) in ${ready_timeout}s"
    fi
    sleep 0.1
    t=$((t + 1))
done
log "the island is up ($ready)"

# An external island brings its own middleware and its own HPC side: the graph listing
# and the HPC link stand-in below are this repository's island's (rmw_zenoh, its messages).
if [ "$target" = external ]; then
    : >"$L4SI_ISLAND_NODES"
    exit 0
fi

# The island's nodes, as the ego's graph shows them before the stack starts: the side
# of every node in the run's graph preflight (ci/testbench/island/graph.py). Two equal
# lists 5 s apart, within L4SI_ISLAND_BOOT_TIMEOUT (QEMU boots in about 10 s).
log "waiting for the island's nodes on the graph"
prev=
t=0
while :; do
    now="$(ros2 node list --no-daemon 2>/dev/null | grep -v -e '^/_ros2cli' -e '^/l4si_' | sort || true)"
    [ -n "$now" ] && [ "$now" = "$prev" ] && break
    [ "$t" -ge "${L4SI_ISLAND_BOOT_TIMEOUT:-180}" ] && die 3 "the island's nodes did not settle on the graph"
    prev="$now"
    sleep 5
    t=$((t + 5))
done
echo "$now" >"$L4SI_ISLAND_NODES"
log "island nodes: $(echo "$now" | tr '\n' ' ')"

# The HPC side of the island's link (heartbeat and capability): N2 offers Autoware the
# autonomous mode only while they arrive. Python needs the island's messages, built here.
[ "${L4SI_HPC_LINK:-1}" = 0 ] && exit 0
ws="$L4SI_WORK/msgs-ws"
log "building autoware_safety_island_msgs for the HPC link ($ws)"
mkdir -p "$ws"
(cd "$ws" && colcon build --base-paths "$L4SI_ROOT/src/autoware_safety_island_msgs" \
    --cmake-args -DBUILD_TESTING=OFF) >"$L4SI_STATE/island-msgs-build.log" 2>&1 ||
    {
        tail -n 40 "$L4SI_STATE/island-msgs-build.log" >&2
        die 3 "the message package build failed"
    }
setsid bash -c "set +u; source $ws/install/local_setup.bash; set -u
    exec python3 $L4SI_TESTBENCH/island/hpc_link.py" >"$L4SI_STATE/island-hpc-link.log" 2>&1 </dev/null &
echo $! >"$L4SI_STATE/island-hpc-link.pid"
