#!/usr/bin/env bash
# cspell:ignore agnocast
# /opt/l4si/bin/play_launch: play_launch with `--parser $L4SI_PLAY_LAUNCH_PARSER` added to
# `play_launch launch` (and `dump launch`) when the caller gave no --parser. See the
# Dockerfile's note: the Rust parser cannot evaluate Autoware 2.x's
# agnocast_env.launch.py. Unset L4SI_PLAY_LAUNCH_PARSER to get play_launch as it is.
set -euo pipefail
# The real one: the next play_launch on PATH (pip's, in Autoware's venv or /usr/local).
self="$(readlink -f "$0")"
real=
while read -r p; do
    [ "$(readlink -f "$p")" = "$self" ] && continue
    real="$p"
    break
done < <(type -ap play_launch)
[ -n "$real" ] || {
    echo "play_launch wrapper: no play_launch on PATH besides $0" >&2
    exit 127
}
parser="${L4SI_PLAY_LAUNCH_PARSER:-}"

if [ -z "$parser" ] || [[ " $* " == *" --parser "* ]] || [[ " $* " == *" --parser="* ]]; then
    exec "$real" "$@"
fi
case "${1:-}" in
launch) exec "$real" launch --parser "$parser" "${@:2}" ;;
dump) [ "${2:-}" = launch ] && exec "$real" dump launch --parser "$parser" "${@:3}" ;;
esac
exec "$real" "$@"
