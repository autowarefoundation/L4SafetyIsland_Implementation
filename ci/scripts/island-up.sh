#!/usr/bin/env bash
# cspell:ignore scensim setsid testbenches zenoh
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Start the safety island next to the stack (L4SI_WITH_ISLAND=1), through the nros CLI.
#
# The island joins the ego's middleware (zenoh, the job's router, the ego pilot's domain),
# so it sees Autoware's topics as a separate ECU would.
#
#   L4SI_ISLAND_TARGET  host (default)  `nros run` of the bringup's host image: a Linux process
#                       emulator        `nros run` of host_freertos (FreeRTOS POSIX port); the
#                                       QEMU Cortex-R52 image (mps3-an536) later, through
#                                       L4SI_ISLAND_IMAGE once system.toml declares it
#                       board           `nros flash --monitor` on the S32Z2 EVB (not wired:
#                                       refused, exit 3); hil is the same
#                       external        an island another repository builds: it brings its
#                                       own L4SI_ISLAND_CMD (and L4SI_ISLAND_BUILD, if any)
#   L4SI_ISLAND_IMAGE   the image of system.toml (default: host, host_freertos)
#   L4SI_ISLAND_BRINGUP its bringup package (default: autoware_safety_island_bringup)
#   L4SI_ISLAND_READY   an extended regular expression for the console line that says the
#                       image is up (default: nano-ros's `session open` (Linux) or its
#                       executor's first spin (FreeRTOS POSIX, which logs no session line))
#   L4SI_ISLAND_READY_TIMEOUT  seconds to wait for it (default 120)
#
# The island runs in the background and is stopped by island-down.sh (SIGINT to its process
# group; `nros run` stops the image). Its console is $L4SI_STATE/island.log.
# TODO(nros13): use `nros run --ready-expect "$L4SI_ISLAND_READY" --ready-file <file>`
# (nano-ros #5508, not in nros12) instead of polling the console here.
set -euo pipefail
source "$(dirname "$0")/lib.sh"
l4si_env

target="${L4SI_ISLAND_TARGET:-host}"
ready="${L4SI_ISLAND_READY:-session open|claimed at first spin}"
ready_timeout="${L4SI_ISLAND_READY_TIMEOUT:-120}"
nros_bin="${L4SI_NROS:-nros}"

case "$target" in
host | emulator)
    bringup="${L4SI_ISLAND_BRINGUP:-autoware_safety_island_bringup}"
    if [ "$target" = host ]; then
        image="${L4SI_ISLAND_IMAGE:-host}"
        build="$nros_bin build $image"
    else
        # A cross image needs a census of its launch, taken from the native build.
        image="${L4SI_ISLAND_IMAGE:-host_freertos}"
        build="$nros_bin configure --census $bringup:$image && $nros_bin build $image"
    fi
    cmd="$nros_bin run $image --router $L4SI_ZENOH_ROUTER"
    ;;
board | hil)
    die 3 "L4SI_ISLAND_TARGET=$target: needs the S32Z2 EVB on this runner and nano-ros's s32z270 [board.flash] and [board.console] entries (\`nros flash --monitor s32z2\`); neither exists yet"
    ;;
external)
    [ -n "${L4SI_ISLAND_CMD:-}" ] || die 3 "L4SI_ISLAND_TARGET=external needs L4SI_ISLAND_CMD"
    build="${L4SI_ISLAND_BUILD:-true}"
    cmd="$L4SI_ISLAND_CMD"
    ;;
*) die 3 "unknown L4SI_ISLAND_TARGET=$target (host, emulator, board, external)" ;;
esac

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

t=0
until grep -qE -- "$ready" "$L4SI_STATE/island.log" 2>/dev/null; do
    if ! kill -0 "$(cat "$L4SI_STATE/island.pid")" 2>/dev/null; then
        tail -n 40 "$L4SI_STATE/island.log" >&2
        die 3 "the island exited before its ready line ($ready)"
    fi
    if [ "$t" -ge "$((ready_timeout * 10))" ]; then
        tail -n 40 "$L4SI_STATE/island.log" >&2
        die 3 "no ready line ($ready) from the island in ${ready_timeout}s"
    fi
    sleep 0.1
    t=$((t + 1))
done
log "the island is up ($ready)"

# The island's nodes, before anything else joins the graph: the preflight graph check of
# the fault cases (ci/testbench-island/case/graph.py) puts them on the island's side.
sleep 2
timeout 30 ros2 node list --no-daemon >"$L4SI_STATE/island_nodes.txt" 2>/dev/null || true
log "island nodes: $(tr '\n' ' ' <"$L4SI_STATE/island_nodes.txt")"
