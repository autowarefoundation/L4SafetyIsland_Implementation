#!/usr/bin/env bash
# shellcheck disable=SC1091 # lib.sh is sourced by path
# Stop the island, its camera and the HPC link stand-in island-up.sh started, if any.
set -uo pipefail
source "$(dirname "$0")/lib.sh"
stop_group "$L4SI_STATE/island-hpc-link.pid" "the HPC link stand-in"
stop_group "$L4SI_STATE/island.pid" "the safety island"
stop_group "$L4SI_STATE/island-camera.pid" "the island's camera"
exit 0
