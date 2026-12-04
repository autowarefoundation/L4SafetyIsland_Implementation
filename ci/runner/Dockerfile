# cspell:ignore agnocast colcon cuda DBUILD DCMAKE dpkg esac installdependencies libz networkx noninteractive nopasswd passwordless pipefail pkgxml procps psmisc rclcpp rosdep rosdistro runasroot rustup scensim startswith tlsv yamale zenoh zstd
# L4 Safety Island integration-test images.
#
# One Dockerfile, three stages; two of them are images you use:
#
#   scensim-build  (throw-away) Autoware's devel image; builds scensim from source
#                  against Autoware and CARLA_VERSION into /opt/scensim-ws/install.
#   stack          Autoware's runtime image + scensim's install + play_launch + the zenoh
#                  router + the Rust/nano-ros toolchain. Everything an integration run
#                  needs, and nothing that talks to GitHub. Run ci/scripts/* in it locally.
#   runner         stack + the GitHub Actions runner and its entrypoint. Only this one
#                  ever holds a runner registration.
#
# CARLA is not in either image: it runs as its own container (ci/runner/compose.yaml).
# CARLA_VERSION must be the server's: scensim's CARLA clients are built for one version
# (1.0, or 0.9.16 for the fallback compose profile) and refuse another server.
#
# Build (from the repository root; the context is ci/runner only):
#   docker build -f ci/runner/Dockerfile --target stack  -t l4si-ci-stack:dev  ci/runner
#   docker build -f ci/runner/Dockerfile --target runner -t l4si-ci-runner:dev ci/runner
# or: ci/runner/build.sh

ARG ROS_DISTRO=humble
ARG AUTOWARE_VERSION=2.1.0
ARG AUTOWARE_IMAGE=ghcr.io/autowarefoundation/autoware
# 1.0 (default) or 0.9.16 (the fallback compose profile carla-0916).
ARG CARLA_VERSION=1.0

# ---------------------------------------------------------------------------
# scensim-build: compile scensim in Autoware's devel image (headers, -dev packages).
# ---------------------------------------------------------------------------
FROM ${AUTOWARE_IMAGE}:universe-devel-${ROS_DISTRO}-${AUTOWARE_VERSION} AS scensim-build
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
USER root
ARG ROS_DISTRO
ARG CARLA_VERSION
# scensim: a commit of https://github.com/NEWSLabNTU/scensim (main). b1647478 is v0.2.1
# plus a pilot's rmw/domain/container_mode/play_launch_config keys (scensim roadmap 096)
# and the CARLA 1.0 clients (roadmap 083).
ARG SCENSIM_REPO=https://github.com/NEWSLabNTU/scensim.git
ARG SCENSIM_REF=b1647478cb1526e333c0e44bcf54f357d3f49093
ARG COLCON_CARGO_ROS2_VERSION=0.5.5

ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo
ENV PATH=/usr/local/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        libz3-dev python3-pip "ros-${ROS_DISTRO}-rclcpp-components" "ros-${ROS_DISTRO}-class-loader" \
        "ros-${ROS_DISTRO}-example-interfaces" "ros-${ROS_DISTRO}-test-msgs" \
    && rm -rf /var/lib/apt/lists/* \
    && pip3 install --no-cache-dir "colcon-cargo-ros2==${COLCON_CARGO_ROS2_VERSION}"

# The checkout, without the CUDA NDT submodule (built separately, not used here).
RUN git clone --filter=blob:none "${SCENSIM_REPO}" /opt/scensim-ws \
    && cd /opt/scensim-ws \
    && git checkout --quiet "${SCENSIM_REF}" \
    && git -c submodule.third_party/cuda_ndt_matcher.update=none \
        submodule update --init --recursive --jobs 8 \
    && git rev-parse HEAD > /opt/scensim-ws/.scensim_ref

# The workspace keeps one path in both stages: colcon-cargo-ros2 resolves the generated
# message crates relative to it, and the install is copied to the same path.
WORKDIR /opt/scensim-ws
# rosdep over the packages colcon builds (not --from-paths src: the components' deps/
# copies hold templates rosdep refuses). Skipped: python-yamale-pip, a pip key no apt
# source resolves; pip installs yamale here.
ARG ROSDEP_SKIP_KEYS="python-yamale-pip"
RUN pip3 install --no-cache-dir yamale
RUN source "/opt/ros/${ROS_DISTRO}/setup.bash" \
    && source /opt/autoware/setup.bash \
    && apt-get update \
    && (rosdep update --rosdistro "${ROS_DISTRO}" || true) \
    && DEBIAN_FRONTEND=noninteractive rosdep install -y --rosdistro "${ROS_DISTRO}" \
        --from-paths $(colcon list --base-paths src -p) --ignore-src \
        --skip-keys "${ROSDEP_SKIP_KEYS}" \
    && rm -rf /var/lib/apt/lists/*

# build/ (CMake trees, cargo targets) is a BuildKit cache, one per CARLA version: a
# rebuild after a scensim bump is incremental. Only install/ lands in the image.
# The CARLA clients pick their LibCarla by a cargo feature (carla-0916, the default, or
# carla-10), which colcon passes to every cargo package alike: they build in a pass of
# their own, after their dependencies and before the packages that depend on them.
ARG CARLA_PACKAGES="acb_bridge carla_manual_control carla_pcd_gen scensim_carla_world"
RUN --mount=type=cache,target=/opt/scensim-ws/build,id=l4si-scensim-build-${CARLA_VERSION} \
    source "/opt/ros/${ROS_DISTRO}/setup.bash" \
    && source /opt/autoware/setup.bash \
    && unset CARLA_DIR \
    && export CARLA_VERSION \
    && export CMAKE_POLICY_VERSION_MINIMUM=3.5 \
    && case "${CARLA_VERSION}" in \
         1.0) carla_feature=carla-10 ;; \
         0.9.16) carla_feature=carla-0916 ;; \
         *) echo "CARLA_VERSION ${CARLA_VERSION}: 1.0 or 0.9.16" >&2; exit 1 ;; \
       esac \
    && read -r -a carla_packages <<<"${CARLA_PACKAGES}" \
    && colcon_args=(--base-paths src --continue-on-error \
        --event-handlers console_direct- console_cohesion- console_stderr+ status- \
        --cmake-args -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=OFF) \
    && { colcon build "${colcon_args[@]}" --packages-up-to "${carla_packages[@]}" \
            --packages-skip "${carla_packages[@]}" --cargo-args --release \
         && colcon build "${colcon_args[@]}" --packages-select "${carla_packages[@]}" \
            --cargo-args --release --no-default-features --features "${carla_feature}" \
         && colcon build "${colcon_args[@]}" --packages-skip "${carla_packages[@]}" \
            --cargo-args --release; } \
       || { for f in log/latest_build/*/stdout_stderr.log; do [ -s "$f" ] || continue; \
              grep -q '^error' "$f" || continue; echo "=== $f"; grep -E -A30 '^error' "$f" | tr -s ' ' | fold -w 300 | grep -vE '^ *"?-' | tail -c 6000; done; exit 1; } \
    ; cp .scensim_ref install/SCENSIM_REF \
    && mkdir -p /opt/scensim-pkgxml \
    && for p in $(colcon list --base-paths src -p); do \
         mkdir -p "/opt/scensim-pkgxml/$p" && cp "$p/package.xml" "/opt/scensim-pkgxml/$p/"; \
       done \
    && find install -name '*.so' -exec strip --strip-unneeded {} + \
    && find install -type f -perm -u+x -path '*/lib/*' -exec sh -c 'file -b "$1" | grep -q ELF && strip --strip-unneeded "$1"' _ {} \; \
    && test -f install/setup.bash

# ---------------------------------------------------------------------------
# stack: what a run needs. No GitHub runner, no credentials.
# ---------------------------------------------------------------------------
FROM ${AUTOWARE_IMAGE}:universe-${ROS_DISTRO}-${AUTOWARE_VERSION} AS stack
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
USER root
ARG ROS_DISTRO
ARG AUTOWARE_VERSION
ARG CARLA_VERSION
ARG PLAY_LAUNCH_VERSION=0.42.0
# The nros CLI release (https://github.com/NEWSLabNTU/nano-ros/releases). A job pins the
# exact toolchain its checkout declares (nros-toolchain.toml) at run time.
ARG NROS_VERSION=0.6.0-nros11
ARG JUST_VERSION=1.59.0
# The repository's rust-toolchain.toml channel, baked in so a job downloads nothing.
ARG RUST_TOOLCHAIN=1.99.0

LABEL org.opencontainers.image.title="l4si-ci-stack" \
      org.opencontainers.image.description="Autoware ${AUTOWARE_VERSION} + scensim (CARLA ${CARLA_VERSION}) + nano-ros toolchain for L4 Safety Island integration tests" \
      org.opencontainers.image.source="https://github.com/autowarefoundation/L4SafetyIsland_Implementation"

# scensim's runtime dependencies: rosdep exec keys of the packages it built.
COPY --from=scensim-build /opt/scensim-pkgxml /tmp/scensim-pkgxml
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        python3-pip zstd xz-utils file jq procps iproute2 psmisc build-essential pkg-config \
        "ros-${ROS_DISTRO}-example-interfaces" "ros-${ROS_DISTRO}-test-msgs" \
        # domain_bridge: carries topics between the ego's domain and an island's own
        "ros-${ROS_DISTRO}-domain-bridge" \
        # rmw_zenoh_cpp and its router rmw_zenohd: the ego's middleware (rmw: zenoh)
        "ros-${ROS_DISTRO}-rmw-zenoh-cpp" \
    && source "/opt/ros/${ROS_DISTRO}/setup.bash" \
    && source /opt/autoware/setup.bash \
    && (rosdep update --rosdistro "${ROS_DISTRO}" || true) \
    && DEBIAN_FRONTEND=noninteractive rosdep install -y --rosdistro "${ROS_DISTRO}" \
        --from-paths /tmp/scensim-pkgxml --ignore-src --dependency-types=exec \
        --skip-keys "python-yamale-pip $(ls /opt/autoware | tr '\n' ' ')" \
    && rm -rf /var/lib/apt/lists/* /tmp/scensim-pkgxml

# Python tools, into Autoware's venv (/opt/autoware-venv, first on PATH, the Python
# scensim was built with): play_launch (the launcher scensim drives) and, where PyPI has
# the release, the CARLA client (carla_poses and carla_basic pilots; the stack itself
# needs none). CARLA 1.0 has no wheel on PyPI, so its image has no client.
RUN pip3 install --no-cache-dir \
        "play_launch==${PLAY_LAUNCH_VERSION}" networkx shapely yamale \
    && case "${CARLA_VERSION}" in \
         0.9.*) pip3 install --no-cache-dir "carla==${CARLA_VERSION}" ;; \
       esac \
    && test "$(pip3 show play_launch | sed -n "s/^Version: //p")" = "${PLAY_LAUNCH_VERSION}"

COPY --from=scensim-build /opt/scensim-ws/install /opt/scensim-ws/install

# play_launch's default (Rust) launch parser cannot evaluate Autoware 2.x's
# agnocast_env.launch.py (`EnvironmentVariable` has no `perform`), and scensim's stack
# starts each pilot as a nested `play_launch launch`. This wrapper, first on PATH, adds
# `--parser $L4SI_PLAY_LAUNCH_PARSER` (python) to `play_launch launch`; drop it once
# play_launch's own parser handles 2.x.
COPY --chmod=755 play_launch-wrapper.sh /opt/l4si/bin/play_launch
ENV PATH=/opt/l4si/bin:$PATH L4SI_PLAY_LAUNCH_PARSER=python

# Rust (for the island's host build) + just + the nros CLI, all under /opt, on PATH for
# every user. Writable by the aw user so jobs can add a component or target.
ENV RUSTUP_HOME=/opt/rust/rustup CARGO_HOME=/opt/rust/cargo NROS_HOME=/opt/nros
ENV PATH=/opt/nros/bin:/opt/rust/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path \
        --default-toolchain "${RUST_TOOLCHAIN}" -c rustfmt,clippy,llvm-tools -t armv8r-none-eabihf \
    && curl --proto '=https' --tlsv1.2 -sSf https://just.systems/install.sh \
        | bash -s -- --tag "${JUST_VERSION}" --to /usr/local/bin \
    && curl -fsSL https://raw.githubusercontent.com/NEWSLabNTU/nano-ros/main/scripts/install.sh \
        | NROS_INSTALL_VERSION="${NROS_VERSION}" sh \
    && nros --version \
    && chown -R aw:aw /opt/rust /opt/nros

# scensim's host settings: Autoware at /opt/autoware, CARLA served by its own container
# (never started by the stack), the zenoh router in the job's container, logs and caches
# under /var/lib/l4si (volumes in compose).
COPY host.yaml /etc/scensim/host.yaml
COPY env.sh /etc/l4si/env.sh
# ~/autoware_data: the writable data_path an Autoware pilot insists on.
RUN mkdir -p /var/lib/l4si/logs /var/lib/l4si/cache /home/aw/autoware_data \
    && chown -R aw:aw /var/lib/l4si /home/aw/autoware_data \
    # HOST_UID remaps aw at start (Autoware's entrypoint) without a chown: keep the
    # shared directories writable for whichever uid aw ends up with.
    && chmod 1777 /var/lib/l4si/logs /var/lib/l4si/cache /home/aw/autoware_data \
    && printf '%s\n' "AUTOWARE_VERSION=${AUTOWARE_VERSION}" \
        "SCENSIM_REF=$(cat /opt/scensim-ws/install/SCENSIM_REF)" \
        "PLAY_LAUNCH_VERSION=${PLAY_LAUNCH_VERSION}" "CARLA_VERSION=${CARLA_VERSION}" \
        "RMW_ZENOH_CPP=$(dpkg-query -W -f '${Version}' "ros-${ROS_DISTRO}-rmw-zenoh-cpp")" \
        "NROS_VERSION=${NROS_VERSION}" "RUST_TOOLCHAIN=${RUST_TOOLCHAIN}" > /etc/l4si/versions

# Autoware 2.1.0's images: map_based_prediction (universe 0.53.2) declares
# lane_change_path_suppression.*, which the parameter file its launch passes
# (autoware_perception_config 0.53.0) lacks, so the node exits at start ("expected [bool]
# got [not set]"). Add the node's own defaults where the key is missing; a release whose
# file has it is left as it is.
ARG MAP_BASED_PREDICTION_PARAMS=/opt/autoware/autoware_perception_config/share/autoware_perception_config/config/object_recognition/prediction/map_based_prediction.param.yaml
RUN f="${MAP_BASED_PREDICTION_PARAMS}" \
    && if [ -f "$f" ] && ! grep -q lane_change_path_suppression "$f"; then \
         sed -i 's/^\(    \)lane_change_detection:$/\1lane_change_path_suppression:\n\1  enable: true\n\1  keep_when_lane_ends: true\n\1  lane_end_rescue_time_horizon: 5.0\n\1lane_change_detection:/' "$f" \
         && grep -q lane_change_path_suppression "$f"; \
       fi

# Autoware's entrypoint stays: it sources ROS and Autoware and drops to the aw user.
WORKDIR /home/aw
CMD ["/bin/bash"]

# ---------------------------------------------------------------------------
# runner: stack + the GitHub Actions runner. Ephemeral: one job per container.
# ---------------------------------------------------------------------------
FROM stack AS runner
ARG RUNNER_VERSION=2.338.2
ARG RUNNER_SHA256=baebf204307bac6193480852732f0aba2ae97b6c5597c244f4d5558390147c40

LABEL org.opencontainers.image.title="l4si-ci-runner"

RUN mkdir -p /opt/actions-runner && cd /opt/actions-runner \
    && curl -fsSL -o runner.tgz \
        "https://github.com/actions/runner/releases/download/v${RUNNER_VERSION}/actions-runner-linux-x64-${RUNNER_VERSION}.tar.gz" \
    && if [ -n "${RUNNER_SHA256}" ]; then echo "${RUNNER_SHA256}  runner.tgz" | sha256sum -c -; fi \
    && tar xzf runner.tgz && rm runner.tgz \
    && ./bin/installdependencies.sh \
    && rm -rf /var/lib/apt/lists/* \
    && chown -R aw:aw /opt/actions-runner \
    # A job has no business with root: drop the image's passwordless sudo.
    && rm -f /etc/sudoers.d/90-user-nopasswd

COPY --chmod=755 entrypoint.sh /usr/local/bin/l4si-runner
ENV RUNNER_ALLOW_RUNASROOT=0
CMD ["/usr/local/bin/l4si-runner"]
