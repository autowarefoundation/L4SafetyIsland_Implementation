<!-- cspell:ignore agnocast fastbin malloc rtss sigsegv carlasim rosbag rosdep scensim zenoh zenohd -->

# Integration tests

Closed-loop tests of Autoware with the safety island: Autoware 2.1.0 drives a simulated
car in CARLA 1.0 through OpenSCENARIO scenarios, and
[scenario_simulator_v2](https://github.com/tier4/scenario_simulator_v2) (SSv2) gives
each run its verdict. [scensim](https://github.com/NEWSLabNTU/scensim) connects the
three. Autoware runs on zenoh (`rmw_zenoh_cpp`), as the island's deployment does
(`[system] rmw` of `src/autoware_safety_island_bringup/system.toml`), and the island
joins that graph as one more ECU: first the host build of this repository, later an
emulated S32Z2 image, then the board. CARLA 0.9.16 stays available as a fallback.

## Architecture

```text
 runner host (GPU)
 +----------------------------------------------------------------------------+
 |  carla container (l4si-carla:1.0 = carlasim/carla:1.0 + AdditionalMaps)    |
 |     CARLA server :2000 (RPC), :2001.. (sensor streams)                     |
 |          ^                                                                 |
 |          | CARLA protocol (private bridge network "l4si")                  |
 |          v                                                                 |
 |  runner container (l4si-ci-runner, one job, then removed)                  |
 |   GitHub Actions runner -> ci/scripts/integration.sh                       |
 |     rmw_zenohd :7447 (the job's zenoh router)                              |
 |     scensim stack (play_launch scensim_launch scensim.launch.xml)          |
 |       scenario side, Cyclone on loopback: SSv2, the bridge, agent relay    |
 |       ego, zenoh, domain 0: Autoware 2.1.0, CARLA vehicle bridge, agent    |
 |                             safety island (host build) <- L4SI_WITH_ISLAND |
 |     scensim run suites/<suite>.yaml  ->  passed / failed / error           |
 +----------------------------------------------------------------------------+
```

- **CARLA** owns the world and the ego's physics. It runs in its own container for the
  life of the host: starting it takes minutes, and scensim is built to reuse one.
  CARLA 1.0 has the classic towns only by their `_Opt` names, in its AdditionalMaps
  content pack, which `ci/runner/carla.Dockerfile` installs into the image (about 7 GB to
  download, once); scensim maps the scenarios' `Town01` to `Town01_Opt`.
- **The stack** (scensim's `scensim.launch.xml`) brings up CARLA's world server, the
  bridge SSv2 talks to, the agent relay, and the ego pilot: Autoware with the Tesla
  Model 3 of `sim_vehicle_spec`, on the simulator's lidar and cameras.
  `ci/testbench/testbench.yaml` declares the ego: Autoware 2.1.0, `rmw: zenoh`
  (`stack-up.sh` sets the staged copy's to `L4SI_RMW`: `zenoh` or `cyclonedds`),
  `domain: 0` (the island's), play_launch's observable container mode and a reload of a wedged
  composable (`config/play_launch.yaml`). The scenario side stays on scensim's Cyclone profile and
  meets the ego over the relay's TCP port.
- **The zenoh router** (`rmw_zenohd`, `L4SI_RMW=zenoh` only) is started by `stack-up.sh` in the job's container;
  `ci/runner/host.yaml` names it to scensim (`zenoh.router`), with `ZENOH_RUNTIME`'s 8
  workers.
- **A run** (`scensim run`) starts SSv2 on a scenario against the stack, runs the
  testbench's judges over the finished run, and exits with the verdict: 0 passed,
  1 failed, 2 error (the stack could not judge the run), 3 refused.
  `ci/scripts/integration.sh` exits with the same code, which is the job's.
- **Between runs** scensim re-initializes the ego (its managed pilot reset), so Autoware
  is not restarted per scenario.
- **No retries.** A run that ends in `error` is the job's verdict. The causes seen so far
  are checked before or during the run instead, each with a bound (below, Readiness).
- **The island**, with `L4SI_WITH_ISLAND=1`, is built from this checkout with the nros
  CLI and started before the stack on the ego's middleware, directly and with no bridge
  (`L4SI_RMW`: `rmw_zenoh_cpp` with the job's router, or `rmw_cyclonedds_cpp`; the
  bringup's domain), so it sees Autoware's topics as a separate ECU would.
  `L4SI_ISLAND_TARGET` picks the tier: `host` (`nros run host --ready-expect`), `qemu`,
  `board` (`nros flash --monitor`, not wired: refused) or `external`.
  With `L4SI_ISLAND_TARGET=qemu` the island is the Cortex-R52 image `L4SI_ISLAND_IMAGE`
  (default `qemu_r52`) in QEMU, built with `nros build` and started with
  `nros run --router none`: the guest reaches the job's router through QEMU's user
  network (`10.0.2.2:7447`, the board's default) in the image's domain, 0, the ego's.
  The image run is the one of that id on `L4SI_RMW`, or `<id>_<rmw>`; with none the run
  is refused (exit 3). No image on Cyclone DDS is declared yet, and the QEMU target is
  zenoh only ([transport.md](../design/transport.md) section 1).
- **One owner per topic.** The island keeps Autoware's names for what it owns, so in a run
  with the island Autoware's own copies of those nodes stay off: `mrm_handler` (I7),
  `mrm_emergency_stop_operator` (I6) and the diagnostic graph's availability converter
  (N2) (`l4si_island_owned` of `ci/testbench/testbench.yaml`, which
  `ci/runner/play_launch-wrapper.sh` turns into play_launch `--exclude`; Autoware is
  unchanged). `island-up.sh` records the island's nodes as the graph shows them before
  the stack starts (`state/island_nodes.txt`); each run's attachment `island`
  (`ci/testbench/island/graph.py`) then checks that no topic has publishers, and no
  service servers, on both the island and the HPC, and ends the run in error otherwise
  (`attachments/island/graph_check.json`). Without the island the nodes start and the
  attachment does nothing.
- **The HPC link.** `island-up.sh` starts `ci/testbench/island/hpc_link.py`, a stand-in
  for the HPC's heartbeat (H7, 100 Hz) and capability vector (H2, 10 Hz), on
  `/si/verified/heartbeat` and `/si/verified/capability` (N1 is not in the images yet):
  N2 offers Autoware the autonomous mode only while both arrive.
- **The emulator's timing.** The `qemu_r52` image runs with `timing = "qemu"`
  (`config/timing/qemu/` of the bringup): emulator-only timeouts, the availability age of
  I7 at 0.5 s (20 ms on a board) and N2's heartbeat timeout at 500 ms (30 ms). Under
  `-icount shift=auto` the guest's CPU per virtual millisecond falls with the host's
  load, and with CARLA and Autoware running its P0 cycle overruns by several ticks.
  Nothing about timing is claimed from QEMU.
- **Fault cases** (rollout step R2) run on a second testbench, `ci/testbench-island`,
  where Autoware's commands reach the car only through the island and a vehicle gate,
  a fault injector freezes and thaws Autoware at the scenario's triggers and a link
  mutator corrupts, delays and drops HPC-link messages; judges grade the island's
  reaction beside the scenario's verdict: `ci/scripts/scenario.sh` and
  `.github/workflows/scenario.yaml`. The first case is `hpc-lost`
  ([ci/testbench-island/case/README.md](../../ci/testbench-island/case/README.md)).

The pieces and their versions are in `/etc/l4si/versions` of the image and in every
run's `versions.txt` artifact; [ci/runner/README.md](../../ci/runner/README.md) lists
where each is pinned.

| Path                                 |                                                                                     |
| ------------------------------------ | ----------------------------------------------------------------------------------- |
| `ci/runner/`                         | the images, compose file, runner registration ([README](../../ci/runner/README.md)) |
| `ci/scripts/`                        | the steps; the same in CI and on a workstation                                      |
| `ci/testbench/`                      | the scensim testbench: `testbench.yaml`, `scensim.lock`, `scenarios/`, `suites/`    |
| `.github/workflows/integration.yaml` | the workflow                                                                        |

### The scripts

| Script                           |                                                                                                                                                                                      |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `integration.sh [suite]`         | all of it: up, run, collect, down; exits with the verdict                                                                                                                            |
| `stack-up.sh`                    | waits for CARLA, stages `ci/testbench` into the work directory, fetches its assets, starts the zenoh router, the island (if asked) and the stack, each in a process group of its own |
| `sim-ready.sh`                   | the simulator's readiness before the first scenario: the stack ready, the town loaded and read back (below)                                                                          |
| `run-scenarios.sh [suite]`       | `scensim run <suite> --wait --ready-timeout`: waits for the stack, runs the suite; each run waits for its pilots                                                                     |
| `collect-artifacts.sh`           | summary, merged JUnit, run directories, stack, router and island logs, versions into `$L4SI_WORK/artifacts`                                                                          |
| `stack-down.sh`                  | stops the stack's process group, the island and the router; CARLA stays                                                                                                              |
| `island-up.sh`, `island-down.sh` | the island through the nros CLI (`L4SI_ISLAND_TARGET=host`, `external`; `board` refused)                                                                                             |
| `scenario.sh [suite]`            | the fault cases of `ci/testbench-island`: `integration.sh` on that testbench, then the run page (`report.md`) from its judges                                                        |
| `emulator.sh [image]`            | the emulator lane, apart from the stack: `nros setup`, `nros build` and `nros run --expect` of an emulated image (below)                                                             |

Settings are environment variables (`ci/scripts/lib.sh` lists them): `L4SI_WORK`,
`CARLA_HOST`, `CARLA_PORT`, `L4SI_READY_TIMEOUT`, `L4SI_PILOT_TIMEOUT`, `L4SI_MAP`,
`L4SI_WITH_ISLAND`, `L4SI_ISLAND_TARGET`, `L4SI_ISLAND_IMAGE`, `L4SI_ISLAND_BUILD`, `L4SI_ISLAND_CMD`,
`L4SI_ISLAND_CHECK`, `L4SI_RMW`, `L4SI_ZENOH_ROUTER`, `L4SI_ZENOH_START`.

### Readiness

Every step before the ego drives has a bound; one that runs out ends the job as an
error (exit 2) with a message that names what was not ready. The times observed are
from the smoke runs on the development host (2026-12-04 and 05).

| Step                         | Who checks                                                                                                                                          | Bound                                                                               | Observed                 |
| ---------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- | ------------------------ |
| CARLA answers                | `stack-up.sh`                                                                                                                                       | `CARLA_READY_TIMEOUT`, 300 s                                                        | at once                  |
| the stack ready              | `sim-ready.sh`: the keeper's state `ready` (CARLA answers, the bridge serves SSv2 once its world server owns CARLA)                                 | `L4SI_READY_TIMEOUT`, 300 s                                                         | about 5 s                |
| the town loaded              | `sim-ready.sh`: the bridge's `load_map` for `L4SI_MAP` (scensim's `preload_map`, as the keeper does on a map switch); CARLA's answer names the town | scensim's 10 s for the service, 120 s for the load                                  | 10.2 s from Town10HD_Opt |
| the town read back           | `sim-ready.sh`: a second load must find it in place (`episode ... kept`)                                                                            | the same                                                                            | under 1 s                |
| the pilots ready             | `scensim run`: the first run starts the pilots on the loaded town, then waits for them                                                              | `L4SI_PILOT_TIMEOUT`, 300 s                                                         | 26 to 36 s               |
| the ego localized at a reset | scensim's vehicle agent: Autoware's own GNSS initialization waited out, then the agent's own                                                        | `align_wait` 90 s (`ci/testbench/config/agent.yaml`) inside the relay's 120 s reset | NDT align 13.3 to 76.4 s |
| the ego engaged              | SSv2                                                                                                                                                | `ssv2.initialize_duration`, 150 s (`testbench.yaml`)                                | 27 to 67 s               |

The stack names no map (`stack-up.sh`): its pilots start on the first run's map, after
`sim-ready.sh` has loaded that town. A town load while the pilots run begins a new CARLA
episode, which ends the ego's vehicle bridge and, before, ended the first run after a
CARLA start in `error`. CARLA runs synchronous with scensim its only ticker, so the world
does not step between scenarios; SSv2's start of the first run is what makes it tick.

`collect-artifacts.sh` writes `readiness.txt`: `sim-ready.sh`'s steps, then from the
stack's logs each pilot start, map switch, ego reset and NDT align with its time and
limit; a step at 75 % of its limit or more is marked `NEAR LIMIT`.

### What a run leaves

`$L4SI_WORK/artifacts/`, uploaded by the workflow as `integration-<run>-<attempt>`:

|                                                      |                                                                                                                                                                                                 |
| ---------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `runs.txt`, `summary.txt`                            | `scensim runs list` and `scensim runs summary`                                                                                                                                                  |
| `suites/<suite>/summary.csv`, `junit.xml`            | the suite's table (its `judges` column included) and merged JUnit                                                                                                                               |
| `runs/<run id>/`                                     | `result.json` (verdict, reason, events, each pilot's `rmw` and `domain`), `timeline.jsonl`, `judges/`, `junit.xml`, `logs/`; a failed or broken run also keeps a rosbag of the ego's key topics |
| `stack.log`, `zenohd.log`, `island*.log`, `runs.log` | the processes the scripts started                                                                                                                                                               |
| `readiness.txt`, `readiness.log`                     | each readiness step's time against its limit (above)                                                                                                                                            |
| `versions.txt`, `scensim.lock`                       | what ran, and the map dataset's pinned commit                                                                                                                                                   |

### The fault cases' NDT settings

A deviation from the scensim profile, in `ci/testbench-island` only (operator decision,
2026-12-18): its `stage.sh` copies the profile's localization settings
(`autoware_sim_profile` `config/2.0.0/localization`) into the staged testbench and lightens
NDT's initial-pose search there; the ego's `sim_loc_config_path` names the copy.

| `ndt_scan_matcher` parameter               | Profile | Fault cases |
| ------------------------------------------ | ------: | ----------: |
| `initial_pose_estimation.particles_num`    |     200 |          50 |
| `initial_pose_estimation.n_startup_trials` |     100 |          25 |
| `ndt.num_threads`                          |      12 |           4 |

Why: the reset that waits for the align has a fixed bound (the agent relay's 120 s,
which scensim does not expose), and the align is CPU-bound. With the profile's settings
it cost 150 to 460 CPU-seconds and, on the shared development host, took 40 to 116 s,
one run over the bound, even with Autoware's automatic initial pose off and the ego's
threads at nice -10 (both kept; ci/testbench-island/case/README.md). `num_threads` goes
back to Autoware's own default, the particles to a quarter. `max_iterations` keeps the
profile's 60: with its 0.05 step, 30 iterations left the estimate 1.4 m from the reset
pose, and SSv2 refused the run (it wants 1 m). With these settings the align took 2.9 to
6.4 s in three hpc-lost runs on the same host at a load of about 50 on 20 threads
(2026-12-18), each passed on its first attempt. The smoke testbench keeps the profile's
settings.

## The emulator lane

The workflow's `emulator` job runs `ci/scripts/emulator.sh` on the same runner, under the
same conditions as `integration`, without CARLA: the Cortex-R52 image `qemu_r52` of
`src/autoware_safety_island_bringup/system.toml` (board `mps3-an536-freertos`, QEMU's
MPS3-AN536) gets its census (`nros configure --census`: the native image of the same
launch file, run in census mode, as build-and-test does), is built with `nros build` and
booted with `nros run`, which starts QEMU and
a zenoh router in the job's container; the guest reaches the router through QEMU's user
network. The run passes when every expected console text appears within
`L4SI_EMULATOR_TIMEOUT` (120 s).

- The expectations are `[image.qemu_r52] expect` of `expect.toml` beside `system.toml`
  when it has that table, else `L4SI_EMULATOR_EXPECT` (one text per line; default
  `si_placeholder_cpp: heartbeat`, the C++ placeholder receiving the Rust placeholder's
  heartbeat).
- While `system.toml` has no `qemu_r52` the script logs a skip and exits 0; an image
  named by argument or `L4SI_EMULATOR_IMAGE` that does not exist is refused (3). A build
  failure or a missing expectation is a failure (1).
- The stack image carries what `nros setup linux` and `nros setup mps3-an536-freertos`
  provision for its `NROS_VERSION` (the cross toolchain, QEMU, the FreeRTOS and lwIP
  sources) and `ninja` for the census build, so a job whose `nros-toolchain.toml` pins
  that release downloads nothing; another pin fetches its own set on first use.
- It leaves `setup.log`, `build.log` and `console.log` in `$L4SI_WORK/artifacts`,
  uploaded as `emulator-<run>-<attempt>`.

Locally, in the stack image:

```bash
docker compose -f ci/runner/compose.yaml run --rm local bash /work/ci/scripts/emulator.sh
```

## Run it locally

Same images, same scripts, no runner and no GitHub token. On a host with Docker, the
NVIDIA container toolkit and a GPU:

```bash
ci/runner/build.sh                                            # once
docker compose -f ci/runner/compose.yaml build carla          # once: CARLA 1.0 + pack
docker compose -f ci/runner/compose.yaml up -d --wait carla   # CARLA 1.0, healthy
docker compose -f ci/runner/compose.yaml run --rm local       # the smoke suite
L4SI_WITH_ISLAND=1 docker compose -f ci/runner/compose.yaml run --rm local
L4SI_RMW=cyclonedds docker compose -f ci/runner/compose.yaml run --rm local
L4SI_SUITE=suites/island.yaml docker compose -f ci/runner/compose.yaml run --rm local
docker compose -f ci/runner/compose.yaml stop carla           # free the GPU
```

On CARLA 0.9.16 instead:

```bash
L4SI_CARLA_VERSION=0.9.16 ci/runner/build.sh                  # :dev-carla-0916
docker compose -f ci/runner/compose.yaml --profile carla-0916 up -d --wait carla-0916
L4SI_STACK_IMAGE=l4si-ci-stack:dev-carla-0916 \
    docker compose -f ci/runner/compose.yaml run --rm local
```

`local` mounts this checkout at `/work` and leaves its artifacts in
`build/integration/artifacts/`.

Without containers, on a host with Autoware 2.1.0, scensim built against it and the
CARLA version that serves, `rmw_zenoh_cpp` and play_launch: point `ci/runner/env.sh` at
your installs and run the scripts directly. scensim's host settings come from
`ci/runner/host.yaml` only inside the images; on your host they are your own
(`~/.config/scensim/host.yaml`, with `zenoh.router` set).

```bash
export L4SI_AUTOWARE_SETUP=/opt/autoware/setup.bash
export L4SI_SCENSIM_SETUP=~/scensim/install/setup.bash
CARLA_HOST=localhost ci/scripts/integration.sh suites/smoke.yaml
echo $?
```

The stack's web UI (every process and its log) is on `L4SI_WEB_ADDR`, default
`127.0.0.1:8080` inside the container.

## Add a scenario

1. Write the `.xosc` into `ci/testbench/scenarios/`. Name the map as
   `$(env SCENSIM_MAPS)/<map>`, the catalog as `$(env SCENSIM_VEHICLES)` and the ego as
   the catalog car `tesla_model3` with the controller `Autoware` (copy
   `drive_to_goal.xosc`); scensim's
   [Scenarios](https://github.com/NEWSLabNTU/scensim/blob/main/docs/reference/scenarios.md)
   lists what it supports.
2. A new map: add it to `take:` in `ci/testbench/testbench.yaml` (datasets: scensim's
   [Maps and assets](https://github.com/NEWSLabNTU/scensim/blob/main/docs/reference/maps-and-assets.md)),
   run `scensim assets fetch` in the staged testbench once and commit the new
   `scensim.lock`.
3. Put it in a suite under `ci/testbench/suites/`: `smoke.yaml` (every nightly, no
   island), `island.yaml` (with the island), or a new one. A suite takes files or
   directories, a parameter grid, repetitions and `expect:` for a scenario that is meant
   to fail ([scensim's suites](https://github.com/NEWSLabNTU/scensim/blob/main/docs/tutorials/05-suites.md)).
4. A check of the run beyond the scenario's verdict is a judge in `testbench.yaml`
   (`judges:`): a program over the finished run directory, recorded beside the verdict
   ([The testbench file](https://github.com/NEWSLabNTU/scensim/blob/main/docs/reference/project-file.md#judges)).
5. Check it: `scensim project check` in the staged testbench parses every scenario,
   suite and pilot; then run the suite locally as above.
6. A new suite in CI: the workflow's `suite` input (dispatch), or change the default in
   `ci/scripts/integration.sh`.

## Status

On scenario-world-bridge (scensim's former name) c2a2879 with CARLA 0.9.16 and the
Autoware 2.0.0 ego on Cyclone, the smoke suite passed (2026-11-15, one RTX 3090 host,
`compose run --rm local`): `integration.sh` exit 0, `drive_to_goal` passed on its retry
(146 s) after a cold-start `error`.

On scensim b1647478, CARLA 1.0 and the Autoware 2.1.0 ego on zenoh, with the ego's fix
overlay (below), the smoke suite passed three times in a row (2026-12-04, the same host,
`compose run --rm local` against one long-lived CARLA): `integration.sh` exit 0 each
time, `drive_to_goal` passing in 96 s, 55 s and 65 s. Two of the three needed the
suite's retry on `error`: the first run after CARLA started loaded Town01_Opt, whose new
episode restarts the ego's vehicle bridge; in another, the ego's localization stayed
initializing through a reset.

With `sim-ready.sh`, no retry, `align_wait` 90 s (2026-12-05, the same host, a load
average of about 40 on 20 threads), the smoke suite passed four times in a row, each on
its first run: once after a CARLA restart (CARLA on Town10HD_Opt; Town01 loaded in
10.2 s before the pilots started), then three times on the loaded town. Pilots ready in
31 to 36 s, the ego localized 21 to 35 s into its reset, Autoware's first NDT align 13.3
to 25.4 s.

Without the overlay, Autoware 2.1.0 did not pass: `pose_instability_detector` exited
("cannot store a negative time point in rclcpp::Time"), `map_based_prediction` exited
on parameters missing from the image's configuration, and `behavior_planning_container`
aborted on rmw_zenoh (`malloc_consolidate(): unaligned fastbin chunk detected`,
ros2/rclcpp#2445).

### The ego's fix overlay

`/opt/l4si-fixes` in the image, built by the Dockerfile's `fixes-build` stage and sourced
last by the ego pilot (`overlays:` in `testbench.yaml`, `workspaces:` in
`ci/runner/host.yaml`), each part pinned by commit (`/etc/l4si/versions`,
`FIX_OVERLAY=`):

- autoware_launch 0.53.1's `autoware_*_config` packages: the files Autoware 2.1.0's
  Debian packages ship; the 0.53.0 tag the image carries lacks parameters its nodes
  declare;
- fixes on four Autoware packages from public forks: autoware_universe
  `csb/rtss-fixes-0.53.0` (pose_instability_detector, blind_spot) and autoware_core
  `csb/rtss-fixes-1.10.0` (ndt_scan_matcher, localization_util);
- rclcpp at the image's release (16.0.21) with
  [`ci/runner/patches/rclcpp-2445-hold-notify-guard-condition.patch`](../../ci/runner/patches/README.md).

Rollout step R1 ends when the nightly smoke has been green for a week.

## Known gaps

- **play_launch's default parser and Autoware 2.x.** The Rust parser cannot evaluate
  `agnocast_env.launch.py` (`EnvironmentVariable` has no `perform`). The stack image puts
  a `play_launch` wrapper first on `PATH` that adds `--parser python`
  (`L4SI_PLAY_LAUNCH_PARSER`, `ci/runner/play_launch-wrapper.sh`); drop it once
  play_launch handles 2.x.
- **Autoware's first NDT align is slow on a loaded host.** The automatic GNSS
  initialization's align at the first reset took 13.3 to 76.4 s on the shared development
  host, the agent's own aligns after it 5 to 13 s; `align_wait` (90 s) bounds it. Watch
  `readiness.txt` for `NEAR LIMIT`.
- **zenoh start-up.** Many zenoh sessions joining at once can wedge a composable; the
  testbench uses observable container mode, a stall reload and `ZENOH_RUNTIME` (scensim
  roadmap 096, trap 3). The large latched point-cloud map was missed in some isolated
  starts there (trap 5); watch for `/autoware/map` errors.
- **CARLA quality.** At `-quality-level=Low` CARLA 0.9.16 crashes (SIGSEGV after
  `close: Bad file descriptor`) when a world loads; the compose file keeps Epic for both
  versions so the sensors see the same scene. CARLA 1.0 at Low is safe and needs less GPU
  memory (`CARLA_QUALITY=Low`).
- **CARLA 1.0's Python client** is not on PyPI: the 1.0 images have no `carla_poses` and
  no `carla_basic` pilot.
- **GPU access.** The compose file uses the NVIDIA container runtime
  (`runtime: nvidia`); on a host whose Docker takes `--gpus` instead, use a device
  reservation (see the comment in `ci/runner/compose.yaml`).
- The island image holds only what `system.launch.xml` launches (N8, N3 and the
  placeholders on main): the hpc-lost case's `expectation`, `outcome` and `latch` judges
  fail, as not available, until N2, I1, I6 and I7 are in it, and stand-ins carry their
  idle duties meanwhile (ci/testbench-island/case/README.md).
- The fault injector freezes with SIGSTOP on this host: its Docker runs cgroup v1, so the
  stack container has no writable cgroup v2 `cgroup.freeze`.
- With `L4SI_RMW=cyclonedds` the ego runs on Cyclone DDS, but the island does not yet:
  no image of the bringup builds on Cyclone DDS (transport.md section 1), so
  `L4SI_WITH_ISLAND=1` is refused (exit 3).
- The board (`l4si-hil`) is reserved, not wired.
