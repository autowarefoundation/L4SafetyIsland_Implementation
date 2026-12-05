<!-- cspell:ignore caselog mcap rosbag scensim sigstop standin zenoh -->

# The HPC-loss case

The first fault case of the island testbench (`ci/testbench-island`): Autoware drives the
ego along Town01's straight at about 30 km/h; at x = 260 the HPC freezes. The safety island
must notice, stop the ego in its lane and keep it stopped after the HPC comes back.

```bash
ci/scripts/scenario.sh                      # in the stack image; the host tier
L4SI_ISLAND_TARGET=emulator ci/scripts/scenario.sh
docker compose -f ci/runner/compose.yaml run --rm -e L4SI_ISLAND_TARGET=host local \
    bash /work/ci/scripts/scenario.sh       # on a workstation, as ci/runner/README.md
```

The workflow is `.github/workflows/scenario.yaml` (dispatch input `island`).

## Where vehicle control lives

Only the island's outputs reach the car:

```text
 HPC tier (frozen at t0)          island tier                       vehicle tier
 Autoware --/control/command/*--> I1 STAND-IN ----/si/command/*--> vehicle gate --/vehicle/arbiter/*--> CARLA bridge
 hpc_heartbeat --/si/in/heartbeat--> island image (nros)  --/si/internal/island_mode--^
```

- **The CARLA bridge** takes `/vehicle/arbiter/{control,gear,turn_indicators,hazard_lights}_cmd`
  (`launch/ego.launch.xml` remaps its inputs by node name; no Autoware node is remapped).
- **The vehicle gate** (`vehicle_gate.py`) is the car's input and the only publisher there.
  It reads island topics only (`/si/command/*`, `/si/internal/island_mode`) and the car's
  status, never Autoware's `/control/command/*`. It arms once the car is AUTONOMOUS and the
  island ADS_ACTIVE, both held 3 s; armed, an island MRM mode latches it (island command
  restamped, hazards on, gear PARK at MRM_COMPLETE). With no island command for 1 s the
  bridge brakes by itself at 2.5 m/s^2 (RFC 5.3, the last resort).
- **The I1 stand-in** (`command_standin.py`) is island-tier and temporary: it forwards
  Autoware's `/control/command/*` to `/si/command/*` unchanged, the nominal half of
  `control_command_gate` (plan I1) and nothing else: no source selection, stop or
  emergency. It stands aside when the island image publishes `/si/command/control_cmd`.
- **The HPC heartbeat** (`hpc_heartbeat.py`) stands in for the HPC's heartbeat node (design
  H7): `HpcHeartbeat` at 100 Hz on `/si/in/heartbeat`, frozen with Autoware.

## The fault

`case/trigger.sh` (the scenario's `CustomCommandAction`, through `L4SI_FAULT_TRIGGER`)
sends `hpc-lost` to `injector.py` over UDP on localhost. The injector freezes every HPC
process: the ego pilot's descendants except the CARLA bridge, scensim's vehicle agent and
the launcher, plus the HPC heartbeat. The zenoh router, the island and the gate run on.

- `L4SI_FREEZE_METHOD=cgroup`: cgroup v2 `cgroup.freeze` on a child of
  `L4SI_FREEZE_CGROUP` (a delegated cgroup, no root); t0 when `cgroup.events` reads
  `frozen 1`.
- `sigstop`: SIGSTOP to each process; t0 when every thread is stopped. The CI containers
  have no writable cgroup v2 mount, so `auto` (the default) uses this there.

It records the last heartbeat it received before t0, and thaws 10 s after the car stands
still (`L4SI_THAW_AFTER_S`), at 60 s at the latest, and whenever it is stopped.

## Logs

Per run, in `runs/<run>/attachments/case/` (scensim's attachment `case`, `attach.sh`):

| File                                                                                   | What                                                                                           |
| -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| `injector.jsonl`, `vehicle_gate.jsonl`, `command_standin.jsonl`, `hpc_heartbeat.jsonl` | one JSON object per event, `t_wall` and `t_mono` (CLOCK_MONOTONIC) on every one (`caselog.py`) |
| `bag/`                                                                                 | rosbag (mcap) of the HPC side and the island's outputs on the ego's zenoh graph; receive times |
| `island_graph.json`                                                                    | the publishers of the island's topics at the run's start                                       |
| `island.log`                                                                           | the island's console during the run (`nros run`; nano-ros stamps its own lines)                |
| `tier`                                                                                 | host, emulator or board                                                                        |
| `judge-<name>.json`, `timeline.json`                                                   | the judges' findings and the run's timeline                                                    |

Beside them, scensim's own: `result.json` (its verdict), `gap_trace/` (the simulator's
pose and speed of the ego per frame), `contacts/`, `logs/` (SSv2, the pilots).

## Judges

`judges.py`, run by scensim over each finished run; scensim records each verdict beside
its own (`judges/<name>.json`). A failed judge is a finding: no run is retried. A judge
whose island node is not in the image fails with "not available"; it passes once the node
is there, with no change to the scenario or the judges.

| Judge                | Passes when                                                                                                                                                                        | Reads                       |
| -------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- |
| `hpc_loss_detected`  | the island publishes a `FaultEvent` with `CODE_HPC_LIVENESS_LOST` (or severity HPC_LOST) after t0. Not available: nothing publishes `/si/internal/fault_event` (N2)                | injector, bag, island_graph |
| `stopped_in_lane`    | the ego stands still after t0, within 0.75 m of its lateral position at t0, with no contact; says whether the island or the bridge's timeout stopped it                            | gap trace, contacts, bag    |
| `latched_after_thaw` | the ego moves less than 0.5 m and stays under 0.1 m/s from the thaw to the run's end, and the island declared the HPC loss (otherwise not available: the stop is not the island's) | gap trace, injector, bag    |
| `timing`             | records detect (t0 to the fault event), decide (to the island's MRM mode) and command (to its first command in MRM); enforces RFC 9.2's 30, 20 and 20 ms on the board tier only    | injector, bag               |

`report.py` turns the artifacts into the run page (`report.md`, the job summary): one
verdict table and one timeline per run. `scenario.sh` exits 1 when scensim passed the run
but a judge did not.
