#!/usr/bin/env bash
# cspell:ignore scensim setsid
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Start the safety island next to the stack (L4SI_WITH_ISLAND=1).
#
# The island here is a host image of the bringup's system.toml (default `host`, nano-ros
# on Linux), built from the same partition map ([tasks.*]) as the board images. It joins
# the ego's middleware (zenoh, the router of the host settings, the ego pilot's domain),
# so it sees the ego Autoware's topics as a separate ECU would.
#
#   L4SI_ISLAND_TARGET  host (default) | qemu | external | hil
#                       external is an island another repository builds: it brings its
#                       own L4SI_ISLAND_CMD (and L4SI_ISLAND_BUILD, if any), mounted
#                       into the container by a compose override of its own.
#                       hil is the real board on a `l4si-hil` runner: not wired yet.
#   L4SI_ISLAND_IMAGE   the host image of the bringup's system.toml (default host)
#   L4SI_ISLAND_BUILD   the build command (default: nros setup and nros build of the image)
#   L4SI_ISLAND_CMD     the command that runs the island (default: `nros run` of the image,
#                       on the ego's router L4SI_ZENOH_ROUTER)
set -euo pipefail
source "$(dirname "$0")/lib.sh"
l4si_env

target="${L4SI_ISLAND_TARGET:-host}"

case "$target" in
host)
    image="autoware_safety_island_bringup:${L4SI_ISLAND_IMAGE:-host}"
    build="${L4SI_ISLAND_BUILD:-nros setup linux && nros build $image}"
    L4SI_ISLAND_CMD="${L4SI_ISLAND_CMD:-nros run --workspace $L4SI_ROOT $image --router $L4SI_ZENOH_ROUTER}"
    ;;
qemu | external)
    [ -n "${L4SI_ISLAND_CMD:-}" ] || die 3 "L4SI_ISLAND_TARGET=$target needs L4SI_ISLAND_CMD"
    build="${L4SI_ISLAND_BUILD:-true}"
    ;;
hil)
    die 3 "L4SI_ISLAND_TARGET=hil runs on a runner labelled l4si-hil (not wired yet)"
    ;;
*) die 3 "unknown L4SI_ISLAND_TARGET=$target" ;;
esac

log "building the island ($target): $build"
(cd "$L4SI_ROOT" && bash -c "$build") >"$L4SI_STATE/island-build.log" 2>&1 ||
    {
        tail -n 40 "$L4SI_STATE/island-build.log" >&2
        die 3 "the island build failed"
    }

cmd="$L4SI_ISLAND_CMD"

# The ego's middleware: RMW, domain and zenoh router, as `scensim seat env ego` gives a shell.
eval "$(scensim seat env ego)"
log "starting the island: $cmd ($RMW_IMPLEMENTATION, ROS_DOMAIN_ID=$ROS_DOMAIN_ID)"
L4SI_STATE="$L4SI_STATE" setsid bash -c "exec $cmd" >"$L4SI_STATE/island.log" 2>&1 </dev/null &
echo $! >"$L4SI_STATE/island.pid"
sleep 2
kill -0 "$(cat "$L4SI_STATE/island.pid")" 2>/dev/null ||
    {
        tail -n 40 "$L4SI_STATE/island.log" >&2
        die 3 "the island exited at start"
    }
