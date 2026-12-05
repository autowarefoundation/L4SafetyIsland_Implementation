#!/usr/bin/env bash
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Run a suite (or a single .xosc) of the staged testbench against the running stack.
#   run-scenarios.sh [suites/smoke.yaml]
# Exit code: scensim's (0 passed, 1 failed, 2 error, 3 refused).
set -uo pipefail
source "$(dirname "$0")/lib.sh"
l4si_env

suite="${1:-suites/smoke.yaml}"
[ -d "$L4SI_TESTBENCH" ] || die 3 "no staged testbench at $L4SI_TESTBENCH (run stack-up.sh first)"
cd "$L4SI_TESTBENCH" || die 3 "cannot enter $L4SI_TESTBENCH"
[ -e "$suite" ] || die 3 "no $suite in the testbench"

log "running $suite (the stack has ${L4SI_READY_TIMEOUT} s to become ready, its pilots ${L4SI_PILOT_TIMEOUT} s)"
scensim run "$suite" --wait "$L4SI_READY_TIMEOUT" --ready-timeout "$L4SI_PILOT_TIMEOUT" 2>&1 |
    tee -a "$L4SI_STATE/runs.log"
code=${PIPESTATUS[0]}
log "$suite: exit $code"
exit "$code"
