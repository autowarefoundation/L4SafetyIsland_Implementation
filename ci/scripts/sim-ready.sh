#!/usr/bin/env bash
# cspell:ignore getmtime pathlib scensim
# shellcheck disable=SC1091 # lib.sh is sourced by path
# The simulator's readiness, before the first scenario: the stack ready (CARLA answers,
# the bridge's world server owns it), then the town (L4SI_MAP) loaded through the bridge,
# as the stack's keeper does on a map switch (scensim.stack.preload_map), and read back
# from CARLA. A world load after the pilots start begins a new episode, which ends the
# ego's vehicle bridge, so the town is loaded here while no pilot runs; the first run then
# starts the pilots on it. Every wait is bounded; each step's time is logged, and also
# written to $L4SI_STATE/readiness.log. Exit: 0 ready, 2 not ready (error), 3 refused.
set -euo pipefail
source "$(dirname "$0")/lib.sh"
l4si_env

[ -d "$L4SI_TESTBENCH" ] || die 3 "no staged testbench at $L4SI_TESTBENCH (run stack-up.sh first)"
logs_dir="$L4SI_LOGS/$(basename "$L4SI_TESTBENCH")"
stack_json="$logs_dir/seat-0-current/stack.json"

note() {
    log "ready: $*"
    printf '%s %s\n' "$(date +%H:%M:%S)" "$*" >>"$L4SI_STATE/readiness.log"
}
fail() {
    note "NOT READY: $*"
    die 2 "$*"
}

# The keeper's stack.json field $1: "" while there is none, or only an earlier stack's.
stack_field() {
    python3 - "$stack_json" "$L4SI_STATE/stack.pid" "$1" <<'PY' 2>/dev/null || true
import json, os, sys
try:
    if os.path.getmtime(sys.argv[1]) < os.path.getmtime(sys.argv[2]):
        sys.exit(0)
    rec = json.load(open(sys.argv[1]))
except (OSError, ValueError):
    sys.exit(0)
print(rec.get(sys.argv[3]) or "")
PY
}

# 1. The stack: the keeper's state `ready` (an external CARLA that answers as the version
#    the images are for, the bridge serving SSv2 once its world server owns CARLA).
t0=$SECONDS
while [ "$(stack_field state)" != ready ]; do
    if [ -f "$L4SI_STATE/stack.pid" ] && ! kill -0 "$(cat "$L4SI_STATE/stack.pid")" 2>/dev/null; then
        tail -n 30 "$L4SI_STATE/stack.log" >&2 || true
        fail "the stack exited before it was ready: $(stack_field error)"
    fi
    if [ "$(stack_field state)" = stopped ]; then
        fail "the stack stopped before it was ready: $(stack_field error)"
    fi
    [ $((SECONDS - t0)) -ge "$L4SI_READY_TIMEOUT" ] &&
        fail "the stack was not ready within ${L4SI_READY_TIMEOUT} s (state '$(stack_field state)'; the bridge does not serve SSv2, or CARLA does not answer); see $L4SI_STATE/stack.log"
    sleep 1
done
note "stack ready in $((SECONDS - t0)) s (limit ${L4SI_READY_TIMEOUT} s)"

# 2. The town, loaded by the bridge's world server (scensim's load_map: up to 10 s for the
#    service and 120 s for the load). Its answer names the map and whether CARLA's
#    episode changed.
# 3. Read back: a second load must find the town in place ("episode ... kept"), so the
#    first scenario's Initialize starts no new episode under the pilots.
preload() {
    python3 - "$stack_json" "$L4SI_MAP" <<'PY'
import json, sys
from pathlib import Path

from scensim import stack

rec = stack.read_json(Path(sys.argv[1]))
print(json.dumps(stack.preload_map(rec, sys.argv[2])))
PY
}
answer_field() { python3 -c 'import json, sys; print(json.loads(sys.argv[1]).get(sys.argv[2]) or "")' "$1" "$2"; }

t0=$SECONDS
answer="$(preload)" || fail "scensim could not load the town $L4SI_MAP: $answer"
state="$(answer_field "$answer" state)"
said="$(answer_field "$answer" message)$(answer_field "$answer" error)"
[ "$state" = loaded ] || fail "CARLA did not load the town $L4SI_MAP ($state): $said"
case "$said" in
*"loaded $L4SI_MAP"*) ;;
*) fail "CARLA's answer does not name the town $L4SI_MAP: $said" ;;
esac
note "town $L4SI_MAP in $((SECONDS - t0)) s: $said"

t0=$SECONDS
answer="$(preload)" || fail "scensim could not read the town back: $answer"
said="$(answer_field "$answer" message)$(answer_field "$answer" error)"
case "$said" in
*"loaded $L4SI_MAP"*" kept"*) ;;
*) fail "CARLA does not hold the town $L4SI_MAP after loading it: $said" ;;
esac
note "town $L4SI_MAP read back in $((SECONDS - t0)) s: $said"
