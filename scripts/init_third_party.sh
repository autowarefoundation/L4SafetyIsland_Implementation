#!/usr/bin/env bash
# Check out the third-party submodules (third_party/README.md) at the
# commits this repository pins: Eigen, OSQP with its QDLDL submodule, fmt,
# tl::expected, and of the Boost superproject only the library submodules
# third_party/boost/libraries.txt names. .gitmodules marks Boost
# `update = none`, so a recursive clone or `git submodule update --init
# --recursive` leaves its 150 libraries alone; this script checks out the
# ones the island uses.
#
# Usage: scripts/init_third_party.sh
set -euo pipefail
cd "$(dirname "$0")/.."

git submodule update --init --recursive --depth 1 -- \
    third_party/eigen/eigen \
    third_party/osqp_vendor/osqp \
    third_party/fmt/fmt \
    third_party/tl_expected/expected

git -c submodule.third_party/boost/boost.update=checkout \
    submodule update --init --depth 1 -- third_party/boost/boost
mapfile -t libs < <(grep '^libs/' third_party/boost/libraries.txt)
git -C third_party/boost/boost submodule update --init --depth 1 -- "${libs[@]}"
