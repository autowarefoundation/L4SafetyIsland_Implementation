<!-- cspell:ignore caselog mcap rosbag scensim selftest sigstop standin zenoh -->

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
 HPC tier (frozen at t0)              island tier                          vehicle tier
 Autoware --/control/command/*-----> I1 STAND-IN --/si/command/*--------> vehicle gate --/vehicle/arbiter/*--> CARLA bridge
 hpc_heartbeat --/si/in/heartbeat--> N2 STAND-IN --/system/operation_mode/availability--> Autoware
                                  \-> island image (nros) --/system/fail_safe/mrm_state, /si/internal/island_mode--> vehicle gate
```

The island keeps Autoware's topic and service names for what it owns, so the two graphs
must publish and serve disjoint names: Autoware's own copies of those nodes are off
(below), and a preflight check ends a run in error when a topic has publishers, or a
service servers, on both sides.

## Autoware nodes left off

The island's ports are plan I1 to I20 (`docs/PLAN-S32Z2.md` section 1.2), N2's
availability, and I17 (`autoware_operation_mode_transition_manager`), which the design
lists (design V1.0 section 4.1, the legacy path beside I18) and the operator assigned to
the island on 2026-12-05. The plan's table has no I17 row yet: that gap is the
operator's to close, not this testbench's. In the testbench's Autoware, a port whose Autoware copy runs and publishes a
topic an island node publishes (the contracts under
`src/autoware_safety_island_bringup/launch/nodes/`) is not started. Autoware 2.1's
launch has no switch for these; the pilot's `l4si_exclude` argument becomes play_launch's
`--exclude` (`ci/runner/play_launch-wrapper.sh`), and Autoware itself is unchanged. The
converter has no name in its launch file, so it is selected by its executable
(`exec:converter_node`); a selector that matches nothing stops the pilot.

| Autoware node                                         | Plan | Island outputs it would collide on                                                                                                                                |
| ----------------------------------------------------- | ---- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/system/mrm_handler`                                 | I7   | `/system/fail_safe/mrm_state`, `/system/emergency/hazard_lights_cmd`                                                                                              |
| `/system/mrm_emergency_stop_operator`                 | I6   | `/system/emergency/control_cmd`, `/system/mrm/emergency_stop/status` (and its `operate`)                                                                          |
| `/system/converter` (diagnostic graph's)              | N2   | `/system/operation_mode/availability`                                                                                                                             |
| `/control/autoware_operation_mode_transition_manager` | I17  | `/system/operation_mode/state`, `/autoware/engage`, `/control/gate_mode_cmd`; serves `/system/operation_mode/change_operation_mode` and `change_autoware_control` |

Left running, with no collision: I1 to I3 (Autoware 2.1 starts its control command gate
only with `use_control_command_gate`, off), I5 (not started by 2.1), I8
`control_validator`, I9 to I12 the trajectory follower (the HPC's nominal command, which
I1 takes as its input), I13 (not started), I14 `shift_decider`, I15 (not started: the
simulator is the vehicle interface), I16 (the CARLA bridge, the simulated car), I19
`autonomous_emergency_braking`, I20 `collision_detector`: the island versions of these
publish under `/si/` or have no contract yet. When their contracts name an Autoware topic,
they join the table. I18 (`vehicle_cmd_gate`, the design's legacy alternative to I1) stays
on the HPC: I1 is the island's gate.

Not off, and why: Autoware's `vehicle_cmd_gate` and the ADAPI still subscribe to the topics
above; with their publishers off they see the island's (or nothing, where the island has
no node yet).

- **The CARLA bridge** takes `/vehicle/arbiter/{control,gear,turn_indicators,hazard_lights}_cmd`
  (`launch/ego.launch.xml` remaps its inputs by node name; no Autoware node is remapped).
- **The vehicle gate** (`vehicle_gate.py`) is the car's input and the only publisher there.
  It reads island outputs only (`/si/command/*`; I7's `/system/fail_safe/mrm_state`, an
  island topic now that Autoware's mrm_handler is off; N3's `/si/internal/island_mode`) and
  the car's status, never Autoware's `/control/command/*`. It arms once the car is
  AUTONOMOUS and the island NORMAL (or ADS_ACTIVE), both held 3 s; armed, an island
  emergency latches it (island command restamped, hazards on, gear PARK at MRM_SUCCEEDED or
  MRM_COMPLETE). With no island command for 1 s the
  bridge brakes by itself at 2.5 m/s^2 (RFC 5.3, the last resort).
- **The I1 stand-in** (`command_standin.py`) is island-tier and temporary: it forwards
  Autoware's `/control/command/*` to `/si/command/*` unchanged, the nominal half of
  `control_command_gate` (plan I1) and nothing else: no source selection, stop or
  emergency. It stands aside when the island image publishes `/si/command/control_cmd`.
  `/si/command/*` is the island's own name for I1's output (the I1 and I16 contracts), not
  a rename of Autoware's: the stand-in exists because I1 is not ported yet.
- **The I6/I7 stand-in** (`mrm_standin.py`) is island-tier and temporary: with Autoware's
  mrm_handler and emergency stop operator off, Autoware cannot drive (its
  `vehicle_cmd_gate` sends nothing before an `MrmState` arrives, and its component state
  monitor holds Autoware INITIALIZING while `/system/emergency/control_cmd` is silent). It
  publishes their idle outputs: `/system/fail_safe/mrm_state` NORMAL, always, and a zero
  `/system/emergency/control_cmd`, which Autoware applies only in an MRM. It never enters
  an MRM (that is I6's and I7's, and the judges count it missing); the gate arms on its
  NORMAL. Each topic is left alone when the island image publishes it.
- **The I17 stand-in** (`transition_standin.py`) is island-tier and temporary: with
  Autoware's transition manager off, nothing would serve the engage path. scensim's agent
  asks the ADAPI for AUTONOMOUS; the ADAPI calls
  `/system/operation_mode/change_operation_mode`, which the stand-in serves: STOP always,
  AUTONOMOUS when the island's availability offers it (it then asks the car for AUTONOMOUS
  on `/control/control_mode_request`), LOCAL and REMOTE refused. It publishes
  `/system/operation_mode/state` (in transition until the car reports AUTONOMOUS),
  `/autoware/engage` (true in AUTONOMOUS) and `/control/gate_mode_cmd` (AUTO), which
  Autoware's `vehicle_cmd_gate` drives on, and serves `change_autoware_control`. Like
  Autoware's manager it keeps AUTONOMOUS when the availability drops (stopping is the
  MRM's job); it has none of Autoware's engage checks (trajectory deviation, a stable
  command). It stands aside when the island image publishes the state.
- **The N2 stand-in** (`availability_standin.py`) is island-tier and temporary: with
  Autoware's converter off, it publishes `/system/operation_mode/availability`
  (`autonomous` while the heartbeat is fresh, `stop` and `emergency_stop` always) so that
  Autoware can engage. It stands aside when the island image publishes the topic.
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

| File                                                                                   | What                                                                                            |
| -------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `injector.jsonl`, `vehicle_gate.jsonl`, `command_standin.jsonl`, `hpc_heartbeat.jsonl` | one JSON object per event, `t_wall` and `t_mono` (CLOCK_MONOTONIC) on every one (`caselog.py`)  |
| `bag/`                                                                                 | rosbag (mcap) of the HPC side and the island's outputs on the ego's zenoh graph; receive times  |
| `island_graph.json`                                                                    | the publishers of the island's topics at the run's start                                        |
| `graph_check.json`                                                                     | the preflight graph check: its verdict and every topic published by both the HPC and the island |
| `island.log`                                                                           | the island's console during the run (`nros run`; nano-ros stamps its own lines)                 |
| `tier`                                                                                 | host, emulator or board                                                                         |
| `judge-<name>.json`, `timeline.json`                                                   | the judges' findings and the run's timeline                                                     |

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

## Preflight graph check

`graph.py` runs in the attachment once the stand-ins are up (the stack and the island are
already). It puts every node of the ego's graph on a side: the island (the image's nodes,
listed by `island-up.sh` before the stack starts, and the island stand-ins), the HPC
(every other node, Autoware's and the HPC heartbeat), or neither (the CARLA bridge,
scensim's agent, the gate and the test's tools). A topic with publishers on both the HPC
and the island side ends the run in error (the attachment exits 1), naming the topic and
both publishers in `graph_check.json` and on the run page. Services are checked the same
way by their servers (parameter services left out); a client on the other side is the
interface, not a collision. `graph_selftest.sh` checks the check on a synthetic graph (a topic
and a service on both sides fail it; an HPC client of an island service passes).

`report.py` turns the artifacts into the run page (`report.md`, the job summary): one
verdict table and one timeline per run. `scenario.sh` exits 1 when scensim passed the run
but a judge did not.
