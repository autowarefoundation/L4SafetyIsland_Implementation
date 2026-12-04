# cspell:ignore carlasim noninteractive pipefail
# CARLA 1.0 with its AdditionalMaps content pack. The carlasim/carla:1.0 image cooks only
# Town10HD_Opt, Town12 and Town15; the classic towns (Town01_Opt to Town07_Opt) come in
# the pack, installed into CarlaUnreal/Packs/ with the package's own carla_pack.py.
#
#   docker compose -f ci/runner/compose.yaml build carla
#
# About 7 GB to download; the archive is removed in the same layer.
ARG CARLA_VERSION=1.0
FROM carlasim/carla:${CARLA_VERSION}
ARG CARLA_VERSION
ARG ADDITIONAL_MAPS_URL=https://downloads.carlasim.com/Linux/AdditionalMaps_${CARLA_VERSION}.tar.gz
# sha256 of AdditionalMaps_1.0.tar.gz (downloads.carlasim.com, 2026-11-17); empty: unchecked.
ARG ADDITIONAL_MAPS_SHA256=5ecf56da4652c664aa9fc2a0bdd21ee0bcb931a84d4f7175559af36234ae55a4
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
USER root
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
USER carla
RUN curl -fsSL -o /tmp/maps.tar.gz "${ADDITIONAL_MAPS_URL}" \
    && if [ -n "${ADDITIONAL_MAPS_SHA256}" ]; then echo "${ADDITIONAL_MAPS_SHA256}  /tmp/maps.tar.gz" | sha256sum -c -; fi \
    && python3 Tools/carla_pack.py install /tmp/maps.tar.gz --server /workspace \
    && rm /tmp/maps.tar.gz
