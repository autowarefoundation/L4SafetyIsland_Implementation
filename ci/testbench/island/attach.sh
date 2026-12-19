#!/usr/bin/env bash
# scensim attachment `island`: started once the run's pilots are ready, before SSv2;
# stopped (SIGINT) after SSv2 ends. In a run with the island in the loop
# (L4SI_WITH_ISLAND=1) it runs the graph preflight (graph.py) on the ego's middleware and
# ends the run in error on a topic or service owned by both sides; otherwise it does
# nothing. Its logs are in $SCENSIM_ATTACHMENT_DIR.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="${SCENSIM_ATTACHMENT_DIR:?run by scensim as an attachment}"
mkdir -p "$out"

if [ "${L4SI_WITH_ISLAND:-0}" = 1 ]; then
    eval "$(scensim seat env ego)"
    if ! python3 "$here/graph.py" >"$out/graph.log" 2>&1; then
        cat "$out/graph.log" >&2
        exit 1
    fi
fi
trap 'exit 0' INT TERM
sleep infinity &
wait
