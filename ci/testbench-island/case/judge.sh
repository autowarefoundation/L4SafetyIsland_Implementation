#!/usr/bin/env bash
# A scensim judge of the case: judge.sh <name> [run_dir]. The island's message types come
# from L4SI_MSGS_WS (ci/scripts/scenario.sh builds it); ROS is the stack's environment.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck disable=SC1091
if [ -n "${L4SI_MSGS_WS:-}" ]; then
    set +u
    source "$L4SI_MSGS_WS/install/local_setup.bash"
    set -u
fi
export PYTHONPATH="$here${PYTHONPATH:+:$PYTHONPATH}"
exec python3 "$here/judges.py" "$@"
