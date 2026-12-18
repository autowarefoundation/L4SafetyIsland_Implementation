#!/usr/bin/env bash
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Tear down what stack-up.sh started: the scensim stack's process group, the island,
# then the zenoh router. CARLA (its own container) stays up for the next job.
set -uo pipefail
source "$(dirname "$0")/lib.sh"

stop_group "$L4SI_STATE/stack.pid" "the scensim stack"
"$(dirname "$0")/island-down.sh" || true
stop_group "$L4SI_STATE/zenohd.pid" "the zenoh router"
exit 0
