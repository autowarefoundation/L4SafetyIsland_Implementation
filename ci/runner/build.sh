#!/usr/bin/env bash
# Build the CI images: l4si-ci-stack (no runner) and l4si-ci-runner (stack + runner).
#   ci/runner/build.sh [tag]          default tag: dev (CARLA 1.0), dev-carla-0916 (0.9.16)
# The CARLA client version follows L4SI_CARLA_VERSION (1.0, or 0.9.16 for the fallback
# compose profile carla-0916). Extra docker build flags via L4SI_BUILD_ARGS, e.g.
#   L4SI_BUILD_ARGS="--build-arg SCENSIM_REF=<commit> --build-arg AUTOWARE_VERSION=2.1.0"
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
carla="${L4SI_CARLA_VERSION:-1.0}"
case "$carla" in
1.0) default_tag=dev ;;
*) default_tag="dev-carla-${carla//./}" ;;
esac
tag="${1:-$default_tag}"
read -r -a extra <<<"${L4SI_BUILD_ARGS:-}"

for target in stack runner; do
    docker build -f "$here/Dockerfile" --target "$target" -t "l4si-ci-$target:$tag" \
        --build-arg "CARLA_VERSION=$carla" "${extra[@]}" "$here"
done
docker image ls --format '{{.Repository}}:{{.Tag}}\t{{.Size}}' | grep -E "^l4si-ci-(stack|runner):$tag"
