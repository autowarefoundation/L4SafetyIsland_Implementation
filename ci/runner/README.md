<!-- cspell:ignore carlasim cuda ipfrag jitconfig rmem scensim zenoh zenohd -->

# Integration runner

The self-hosted GitHub Actions runner for the integration tests: Autoware 2.1.0 on
zenoh + the safety island + [scensim](https://github.com/NEWSLabNTU/scensim) on CARLA 1.0
(0.9.16 as a fallback). What the tests do and how to run them without a runner:
[docs/testing/integration.md](../../docs/testing/integration.md). The one-time steps an
administrator takes are in [docs/ci/repository-setup.md](../../docs/ci/repository-setup.md),
section 5.

| File                  |                                                                                                   |
| --------------------- | ------------------------------------------------------------------------------------------------- |
| `Dockerfile`          | the images: `stack` (Autoware + scensim + toolchains) and `runner` (`stack` + the Actions runner) |
| `build.sh`            | builds both images                                                                                |
| `compose.yaml`        | the host's services: `carla` (1.0), `carla-0916` (fallback), `runner`, `local`                    |
| `carla.Dockerfile`    | CARLA 1.0 with its AdditionalMaps pack (the classic towns), the image of the `carla` service      |
| `register.sh`         | registration and the runner loop (admin, on the runner host)                                      |
| `entrypoint.sh`       | the runner container's command                                                                    |
| `host.yaml`, `env.sh` | scensim's host settings and the step environment, baked into the images                           |

## Versions

| Part      | Version                                                                                                                                               | Where                                                                       |
| --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| Autoware  | 2.1.0 (`ghcr.io/autowarefoundation/autoware:universe-humble-2.1.0`)                                                                                   | `Dockerfile` `AUTOWARE_VERSION`                                             |
| CARLA     | 1.0 (`carlasim/carla:1.0` + AdditionalMaps pack, sha256-pinned); fallback 0.9.16                                                                      | `carla.Dockerfile`, `compose.yaml`; `Dockerfile` `CARLA_VERSION` must match |
| scensim   | `b1647478` (main: v0.2.1 + the pilot middleware keys of its roadmap 096)                                                                              | `Dockerfile` `SCENSIM_REF`                                                  |
| HPC RMW   | `rmw_zenoh_cpp` (ROS 2 Humble's), one `rmw_zenohd` router per job                                                                                     | `ci/testbench/testbench.yaml`, `host.yaml`, `stack-up.sh`                   |
| Ego fixes | autoware_launch 0.53.1 configs; autoware_universe and autoware_core fork fixes; rclcpp 16.0.21 + #2445 patch                                          | `Dockerfile` `fixes-build`, `patches/`                                      |
| Emulator  | `nros setup` of nros nightly-2026-12-12 for `linux` and `mps3-an536-freertos`: QEMU 11.0.0-nros9 (machine `mps3-an536`), arm-none-eabi-gcc 13.2-nros5 | `Dockerfile` `NROS_VERSION`, `NROS_SETUP_BOARDS`                            |
| Others    | play_launch 0.45.0, Rust 1.99.0, just 1.59.0, nros nightly-2026-12-12, runner 2.338.2                                                                 | `Dockerfile`                                                                |

Autoware 2.0.0, the release the design targets, and 2.1.0 have byte-identical messages
for everything L4 uses; 2.1.0 is the release the lab's MRM scenarios pass on.

## Images

One Dockerfile, two images built from it:

| Image            | Base                                                                  | Adds                                                                                                                                                                                                                                                                                                           | Size          |
| ---------------- | --------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------- |
| `l4si-ci-stack`  | `ghcr.io/autowarefoundation/autoware:universe-humble-2.1.0` (runtime) | scensim (built in `universe-devel-humble-2.1.0` for one CARLA version, copied to `/opt/scensim-ws/install`), its runtime deps, `rmw_zenoh_cpp`, play_launch, Rust (the repository's channel), just, the `nros` CLI and its emulator boards' set (`nros setup`: QEMU, arm-none-eabi-gcc, FreeRTOS/lwIP sources) | about 11.4 GB |
| `l4si-ci-runner` | `l4si-ci-stack`                                                       | the Actions runner (pinned version and checksum), its entrypoint; no sudo                                                                                                                                                                                                                                      | + 1.0 GB      |

Why a base and a layer rather than one image: the `stack` image is everything a run
needs and holds no runner and no credentials, so a developer runs the same scripts in it
on a workstation (`compose run local`), and a runner version bump rebuilds one thin layer.
Why not more layers: Autoware, scensim and the toolchain change together (scensim is
built against that Autoware and that CARLA), so splitting them buys nothing.

Not in the images: CARLA (its own container, long-lived, the only one with a GPU), and no
CUDA/TensorRT: the ego uses the default lidar detector and the simulator's traffic
lights, which need neither. CARLA 1.0 has no Python client on PyPI, so the 1.0 images
lack `carla_poses` and the `carla_basic` pilot; the 0.9.16 images have them.

```bash
ci/runner/build.sh                                  # l4si-ci-{stack,runner}:dev, CARLA 1.0
L4SI_CARLA_VERSION=0.9.16 ci/runner/build.sh        # :dev-carla-0916, the fallback
L4SI_BUILD_ARGS="--build-arg SCENSIM_REF=<commit>" ci/runner/build.sh nightly
```

Build arguments: `AUTOWARE_VERSION` (2.1.0), `CARLA_VERSION` (1.0; `build.sh` sets it from
`L4SI_CARLA_VERSION`), `SCENSIM_REF` (a scensim commit), `PLAY_LAUNCH_VERSION`,
`NROS_VERSION`, `NROS_SETUP_BOARDS` (the boards `nros setup` provisions for that release,
default `linux mps3-an536-freertos`), `RUST_TOOLCHAIN`, `RUNNER_VERSION` + `RUNNER_SHA256`.
`/etc/l4si/versions` in the image lists what was built (`NROS_TOOL_*`, `QEMU` included);
every run uploads it.

`NROS_VERSION` follows the root `nros-toolchain.toml`: a job on another pin still works,
but fetches that release and its board set on first use. After a pin moves, rebuild with
the new release (and `RUST_TOOLCHAIN` if `rust-toolchain.toml` moved with it), then change
the defaults here:

```bash
L4SI_BUILD_ARGS="--build-arg NROS_VERSION=<release> --build-arg PLAY_LAUNCH_VERSION=<version>" \
    ci/runner/build.sh
```

Keep Docker's data root on a fast disk with room: the devel base image is large and the
scensim build keeps its `build/` tree in a BuildKit cache per CARLA version
(`id=l4si-scensim-build-<version>`), so a rebuild after a scensim bump is incremental. A
cold build takes about 30 minutes, most of it scenario_simulator_v2.

## The host

- Linux x86_64, Docker with the compose plugin and the NVIDIA container toolkit
  (`nvidia` runtime). An NVIDIA GPU with room for CARLA on Town01: about 4 GB for 0.9.16;
  CARLA 1.0 with the ego's sensor set measured 11 GB at Epic and 8.5 GB at Low on another
  host (scensim roadmap 083). The host runs one job at a time.
- No `--privileged`, no host network, no Docker socket in any container. The CARLA,
  `runner` and `local` services share a private bridge network; scensim's scenario side
  runs Cyclone DDS on each container's own loopback (its localhost profile), and the ego's
  zenoh router runs inside the job's container, so two hosts' stacks, or the host's own
  ROS processes, never see each other.
- DDS socket buffers: the scenario side's Cyclone needs the kernel's `net.core.rmem_max`
  raised, which a container cannot do. Once per host, as root:
  [docs/ci/repository-setup.md](../../docs/ci/repository-setup.md), section 5.

## Register the runner

The runner is **ephemeral**: one container takes one job and exits, and the next job
gets a fresh container from the image. Nothing a job writes (checkout, build, logs,
credentials) reaches the next one, except the map cache volume `l4si-cache`.

### 1. A token, kept on the host

An admin of the repository (or organization) makes a fine-grained personal access token:

| Scope               | Permission                                              |
| ------------------- | ------------------------------------------------------- |
| repository runner   | the repository, "Administration: Read and write"        |
| organization runner | the organization, "Self-hosted runners: Read and write" |

Store it on the runner host only, readable by the account that runs the loop:

```bash
install -d -m 700 ~/.config/l4si-runner
( umask 077; cat > ~/.config/l4si-runner/token )   # paste, then Ctrl-D
```

Never commit it, never pass it to a container, never put it in a workflow or a secret
the workflow can read. `register.sh` gives it to `curl` on stdin; only single-use
just-in-time configs leave the host's shell.

### 2. Build, start CARLA, run the loop

```bash
ci/runner/build.sh
export L4SI_RUNNER_REPO=autowarefoundation/L4SafetyIsland_Implementation
# or: export L4SI_RUNNER_ORG=<org>   (L4SI_RUNNER_GROUP_ID=<id> for a runner group)
ci/runner/register.sh loop
```

`loop` starts the CARLA service (`L4SI_CARLA_SERVICE`, default `carla`), then forever:
asks GitHub for a just-in-time runner config (`generate-jitconfig`: name
`l4si-<host>-<time>`, labels `self-hosted,linux,x64,l4si-integration`), runs
`docker compose run --rm runner` with it, and waits for that one job to finish. Run it
under a service manager (a systemd user unit, tmux) on the host. Stop it with Ctrl-C; a
runner that was idle unregisters itself when its config expires.

The fallback, CARLA 0.9.16, with images built for it:

```bash
L4SI_CARLA_VERSION=0.9.16 ci/runner/build.sh
docker compose -f ci/runner/compose.yaml stop carla
L4SI_CARLA_SERVICE=carla-0916 L4SI_RUNNER_IMAGE=l4si-ci-runner:dev-carla-0916 \
    ci/runner/register.sh loop
```

Without the loop, a single registration:

```bash
docker compose -f ci/runner/compose.yaml up -d --wait carla
ACTIONS_RUNNER_JITCONFIG="$(ci/runner/register.sh jit)" \
    docker compose -f ci/runner/compose.yaml run --rm runner
```

or the classic flow with a one-hour registration token (`--ephemeral` is still set by the
entrypoint):

```bash
RUNNER_URL=https://github.com/<owner>/<repo> RUNNER_TOKEN="$(ci/runner/register.sh token)" \
    docker compose -f ci/runner/compose.yaml run --rm -e RUNNER_URL -e RUNNER_TOKEN runner
```

### 3. Turn the workflow on

In the repository's settings, Actions variables:

| Variable                               |                                                                                                                     |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `L4SI_INTEGRATION_RUNNER=true`         | the `integration` job runs (without it, it is skipped: forks and repositories without the runner never queue a job) |
| `L4SI_INTEGRATION_IN_MERGE_QUEUE=true` | also on the merge queue (`merge_group`); leave it unset until rollout step R3 (the island in the loop)              |
| `L4SI_HIL_RUNNER=true`                 | the reserved `hil` job, once a board runner labelled `l4si-hil` exists                                              |

With the first variable set, the nightly schedule runs the smoke suite. Labels:
`run:integration` on a pull request runs the job for that PR (branches of this
repository only).

### Upkeep

```bash
ci/runner/register.sh list     # the scope's self-hosted runners
ci/runner/register.sh prune    # remove offline ones named l4si-*
docker compose -f ci/runner/compose.yaml restart carla   # a CARLA that stopped answering
docker compose -f ci/runner/compose.yaml stop carla      # free the GPU between campaigns
docker volume rm l4si-integration_l4si-cache             # drop the cached maps
```

A job takes CARLA as it finds it: `ci/scripts/sim-ready.sh` loads the suite's town before
the ego starts, so a CARLA that was restarted (it starts on Town10HD_Opt) or left on
another town costs one town load, not a failed run. Nothing retries: a run that ends in
`error` fails the job, and the job log and `readiness.txt` name the step that was not
ready ([docs/testing/integration.md](../../docs/testing/integration.md), Readiness).

Security notes: a job runs code from this repository with the runner's network access
and the GPU host's CARLA, so the workflow runs only for same-repository branches, the
schedule, dispatch and the merge queue, never for a fork's pull request. The runner user
has no sudo in the image; the container has `SYS_NICE` and no other added capability.

## Hardware in the loop (later)

The S32Z2 board will sit on its own runner labelled `l4si-hil` (the reserved `hil` job in
`.github/workflows/integration.yaml`, and `L4SI_ISLAND_TARGET=hil` in
`ci/scripts/island-up.sh`). Which host carries it, and the island's link to the HPC side,
are open; the board's zenoh traffic reaches the job's router through
`L4SI_ZENOH_ROUTER` (or `L4SI_ZENOH_START=0` and a router on the board host). Not wired
yet.
