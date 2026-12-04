#!/usr/bin/env bash
# Run cppcheck on the C and C++ sources of the repository with the flags of
# autoware_core's cppcheck workflow and its .cppcheck_suppressions.
#
# The sources are the tracked .c and .cpp files under src/ and platforms/, so
# nothing nano-ros generates is checked. Each package's include/ directory is
# on the include path; headers outside the repository are not resolved
# (missingInclude is suppressed, as in Autoware).
#
# Usage: scripts/run_cppcheck.sh   (CPPCHECK=<path> to use another binary)
set -euo pipefail
cd "$(dirname "$0")/.."
cppcheck="${CPPCHECK:-cppcheck}"

mapfile -t sources < <(git ls-files -- 'src/*.c' 'src/*.cpp' 'platforms/*.c' 'platforms/*.cpp')
if [ "${#sources[@]}" -eq 0 ]; then
    echo "cppcheck: no C or C++ sources"
    exit 0
fi

includes=()
for dir in src/*/include platforms/*/include; do
    [ -d "$dir" ] && includes+=("-I$dir")
done

echo "cppcheck: $("$cppcheck" --version)"
# cspell: ignore exitcode suppr
exec "$cppcheck" \
    --enable=all \
    --inconclusive \
    --check-level=exhaustive \
    --error-exitcode=1 \
    --suppressions-list=.cppcheck_suppressions \
    --inline-suppr \
    "${includes[@]}" \
    "${sources[@]}"
