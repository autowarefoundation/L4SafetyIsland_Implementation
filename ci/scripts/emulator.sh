#!/usr/bin/env bash
# cspell:ignore tomli tomllib
# shellcheck disable=SC1091 # lib.sh is sourced by path
# The emulator lane: build an emulated image of the bringup's system.toml and boot it with
# `nros run`, graded by its console. No CARLA, no stack.
#   emulator.sh [image]      default: L4SI_EMULATOR_IMAGE, else qemu_r52
#
#   L4SI_EMULATOR_IMAGE    the image id ([image.<id>] of system.toml)
#   L4SI_EMULATOR_TIMEOUT  seconds `nros run` waits for the expectations (default 120)
#   L4SI_EMULATOR_EXPECT   console texts, one per line, for an image expect.toml (beside
#                          system.toml) has no table for (default: the C++ placeholder's
#                          heartbeat line)
#
# The default image not in system.toml yet is a skip (exit 0); an image named by argument
# or L4SI_EMULATOR_IMAGE that is not there is refused. Exit codes as integration.sh's:
# 0 passed, 1 the build failed or an expectation was not seen, 3 refused.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/lib.sh"
l4si_env

bringup_dir="$L4SI_ROOT/src/autoware_safety_island_bringup"
bringup="$(basename "$bringup_dir")"
image="${1:-${L4SI_EMULATOR_IMAGE:-}}"
named=1
if [ -z "$image" ]; then
    image=qemu_r52
    named=0
fi
timeout="${L4SI_EMULATOR_TIMEOUT:-120}"
out="$L4SI_WORK/emulator"
mkdir -p "$out" "$L4SI_ARTIFACTS"

# The image's board, and its expectations: expect.toml's [image.<id>] expect when it has
# one ({param:...} resolved by .github/scripts/image_matrix.py), else L4SI_EMULATOR_EXPECT.
# One line each; the board first.
lines="$(
    python3 - "$bringup_dir" "$image" <<'PY'
import sys
from pathlib import Path
try:
    import tomllib
except ModuleNotFoundError:
    try:
        import tomli as tomllib
    except ModuleNotFoundError:
        import toml as tomllib
bringup, image = Path(sys.argv[1]), sys.argv[2]
sys.path.insert(0, str(bringup.parents[1] / ".github" / "scripts"))
try:
    from image_matrix import resolve
except ImportError:
    resolve = None
table = tomllib.loads((bringup / "system.toml").read_text()).get("image", {}).get(image)
if table is None:
    sys.exit(0)
print(table.get("board", ""))
expect_path = bringup / "expect.toml"
if expect_path.exists():
    for text in tomllib.loads(expect_path.read_text()).get("image", {}).get(image, {}).get("expect", []):
        if resolve is not None:
            text = resolve(text, image, table.get("args", {}), bringup)
        elif "{param:" in text:
            sys.exit(f"expect.toml: image {image}: {text!r}: no image_matrix.py to resolve it")
        print(text)
PY
)" || die 3 "cannot read $bringup_dir/system.toml"

if [ -z "$lines" ]; then
    if [ "$named" = 0 ]; then
        log "skipped: no [image.$image] in $bringup/system.toml"
        exit 0
    fi
    die 3 "no [image.$image] in $bringup/system.toml"
fi
mapfile -t expect <<<"$lines"
board="${expect[0]}"
expect=("${expect[@]:1}")
source_of_expect="expect.toml"
if [ "${#expect[@]}" = 0 ]; then
    mapfile -t expect <<<"${L4SI_EMULATOR_EXPECT:-si_placeholder_cpp: heartbeat}"
    source_of_expect="L4SI_EMULATOR_EXPECT"
fi
expect_args=()
for text in "${expect[@]}"; do
    [ -n "$text" ] && expect_args+=(--expect "$text")
done
[ "${#expect_args[@]}" -gt 0 ] || die 3 "image $image: no expectation"

cd "$L4SI_ROOT" || die 3 "no $L4SI_ROOT"
log "image $bringup:$image (board $board), expectations from $source_of_expect: ${expect[*]}"
# linux: the native build the census takes. Both are in the stack image for its
# NROS_VERSION; for another pin this fetches them.
log "nros setup linux $board"
{ nros setup linux && nros setup "$board"; } >"$out/setup.log" 2>&1 || {
    tail -n 40 "$out/setup.log" >&2
    die 3 "nros setup failed"
}
# A cross image is checked against a census of the code: the native image built from the
# same launch file, run in census mode (as build-and-test does).
log "nros configure --census $bringup:$image; nros build $bringup:$image"
{ nros configure --census "$bringup:$image" && nros build "$bringup:$image"; } >"$out/build.log" 2>&1 || {
    tail -n 60 "$out/build.log" >&2
    cp "$out"/*.log "$L4SI_ARTIFACTS/"
    die 1 "the build of $image failed"
}
log "nros run $bringup:$image (up to ${timeout}s)"
nros run "$bringup:$image" --timeout "$timeout" "${expect_args[@]}" 2>&1 | tee "$out/console.log"
code="${PIPESTATUS[0]}"
cp "$out"/*.log "$L4SI_ARTIFACTS/"
case $code in
0) log "verdict: passed" ;;
*)
    log "verdict: failed (nros run exited $code)"
    code=1
    ;;
esac
exit "$code"
