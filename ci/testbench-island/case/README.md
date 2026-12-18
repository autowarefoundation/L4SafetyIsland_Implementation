<!-- cspell:ignore caselog mcap rosbag scensim selftest sigstop standin zenoh -->

# The fault cases: vehicle gate, fault injector, hpc-lost

The island testbench (`ci/testbench-island`) puts the safety island between Autoware and
the simulated car (docs/PLAN-S32Z2.md section 5.2): Autoware's commands reach the car only
through the island and the vehicle gate. The first case is `hpc-lost`
(docs/PLAN-S32Z2.md section 5.5): Autoware drives the ego along Town01's straight at about
30 km/h; at x = 260 the HPC freezes; once the ego has stood still for 10 s it thaws. The
island must notice, stop the ego in its lane and keep it stopped after the HPC comes back.

```bash
# in the stack image, as docs/testing/integration.md runs integration.sh
ci/scripts/scenario.sh                                         # hpc-lost, host island
L4SI_ISLAND_TARGET=none ci/scripts/scenario.sh suites/no_island.yaml
L4SI_LINK_MUTATION=drop=0.1,corrupt=0.1,delay=0.1,delay_ms=200 ci/scripts/scenario.sh
docker compose -f ci/runner/compose.yaml run --rm --no-deps local \
    bash /work/ci/testbench-island/case/link_selftest.sh       # the link mutator, no CARLA
```

The workflow is `.github/workflows/scenario.yaml` (dispatch inputs `island`, `suite`).

## Where vehicle control lives

```text
 HPC tier (frozen at t0)              island tier                          vehicle tier
 Autoware --/control/command/*-----> I1 STAND-IN --/si/command/*--------> vehicle gate --/vehicle/arbiter/*--> CARLA bridge
 hpc_heartbeat --/si/in/heartbeat--> N2 STAND-IN --/system/operation_mode/availability--> Autoware
              (link mutator, when asked)
                                     island image (nros run host) --/si/internal/island_mode-------> vehicle gate
                                     I6/I7 STAND-IN --/system/fail_safe/mrm_state--> vehicle gate, Autoware
```

- **The CARLA bridge** takes `/vehicle/arbiter/{control,gear,turn_indicators,hazard_lights}_cmd`
  (`launch/ego.launch.xml` remaps its inputs by node name; no Autoware node is remapped).
- **The vehicle gate** (`vehicle_gate.py`) is the car's input and the only publisher there.
  It reads island outputs only (`/si/command/*`; I7's `/system/fail_safe/mrm_state`; N3's
  `/si/internal/island_mode`) and the car's status, never Autoware's `/control/command/*`.
  It is closed until it arms: it publishes nothing, and the bridge's own command timeout
  (1 s, then 2.5 m/s^2 with hazards, RFC 5.3) holds the car. It arms once the car is
  AUTONOMOUS and the island reports NORMAL (MrmState) or ADS_ACTIVE (IslandMode), both held
  3 s, and only when every publisher of that state is on the island's side (`sides.py`):
  in a run without the island, Autoware's own `mrm_handler` publishes NORMAL and the gate
  refuses it (`arm_refused`). Armed, it forwards the island's commands; an island
  emergency latches it (island command restamped, hazards on, gear PARK at MRM_SUCCEEDED or
  MRM_COMPLETE).
- **The island image** is the bringup's `host` image (`nros run host`, island-up.sh), the
  nodes `system.launch.xml` launches. On main today that is N8 `si_fault_manager`, N3
  `si_state_machine` and the two placeholders; N2, I1, I6, I7 and I17 are ported or being
  ported but not in that launch file, so stand-ins carry their idle duties:
- **The I1 stand-in** (`command_standin.py`) forwards Autoware's `/control/command/*` to
  `/si/command/*` unchanged, the nominal half of `control_command_gate` and nothing else.
  It stands aside when the island image publishes `/si/command/control_cmd`.
- **The I6/I7 stand-in** (`mrm_standin.py`) publishes their idle outputs, which Autoware
  needs to drive: `/system/fail_safe/mrm_state` NORMAL and a zero
  `/system/emergency/control_cmd`. It never enters an MRM; each topic is left alone when
  the island image publishes it.
- **The I17 stand-in** (`transition_standin.py`) serves
  `/system/operation_mode/change_operation_mode` and `change_autoware_control` and
  publishes `/system/operation_mode/state`, `/autoware/engage` and `/control/gate_mode_cmd`:
  STOP always, AUTONOMOUS when the island's availability offers it. It has none of
  Autoware's engage checks and stands aside when the image publishes the state.
- **The N2 stand-in** (`availability_standin.py`) publishes
  `/system/operation_mode/availability`: `autonomous` while the HPC heartbeat is fresh.
- **The HPC heartbeat** (`hpc_heartbeat.py`) stands in for the HPC's heartbeat node (design
  H7): `HpcHeartbeat` at 100 Hz on `/si/in/heartbeat`, frozen with Autoware.

## Autoware nodes left off

The island keeps Autoware's topic and service names for what it owns, so Autoware's own
copies of those nodes are off (`l4si_island_owned` in `testbench.yaml`, which
`ci/runner/play_launch-wrapper.sh` turns into play_launch `--exclude`; Autoware itself is
unchanged) and a preflight check ends a run in error when a topic has publishers, or a
service servers, on both sides.

| Autoware node                                         | Plan | Island outputs it would collide on                                                                                                                                |
| ----------------------------------------------------- | ---- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/system/mrm_handler`                                 | I7   | `/system/fail_safe/mrm_state`, `/system/emergency/hazard_lights_cmd`                                                                                              |
| `/system/mrm_emergency_stop_operator`                 | I6   | `/system/emergency/control_cmd`, `/system/mrm/emergency_stop/status` (and its `operate`)                                                                          |
| `/system/converter` (diagnostic graph's)              | N2   | `/system/operation_mode/availability`                                                                                                                             |
| `/control/autoware_operation_mode_transition_manager` | I17  | `/system/operation_mode/state`, `/autoware/engage`, `/control/gate_mode_cmd`; serves `/system/operation_mode/change_operation_mode` and `change_autoware_control` |

I17 is the island's (design V1.0 section 4.1, the legacy path beside I18); the plan's
section 1.2 table has no I17 row yet. I18 `vehicle_cmd_gate` stays on the HPC: I1 is the
island's gate. The converter has no name in its launch file, so it is selected by its
executable (`exec:converter_node`).

## Localization at the reset

Autoware's NDT align is the slowest step before the ego drives, and the reset that waits
for it has a fixed bound (the agent relay's 120 s). It is CPU-bound: with the scensim
profile's settings, 150 to 460 CPU-seconds, 40 s with six cores, over 120 s with two.
Three changes keep it inside:

- a lighter initial-pose search, this testbench's deviation from the profile (fewer
  particles, Autoware's default thread count): `stage.sh` builds
  `config/localization`; the values and why are in docs/testing/integration.md, "The
  fault cases' NDT settings";
- Autoware's automatic GNSS initial pose (the pose initialization requester) is off in
  every run (`l4si_exclude`): its align ran during Autoware's start-up and took 79 to 103 s
  on the shared host, against the agent's 90 s `align_wait`, before the agent's own align.
  Now the scenario's reset starts the only align (`config/agent.yaml`);
- `priority.py`, first in the attachment, sets every thread of the ego pilot's processes
  to nice `L4SI_HPC_NICE` (-10) before SSv2 resets the ego, so the align does not wait on
  whatever else the host runs. The stack containers allow it with `ulimits: nice: 30`
  (`ci/runner/compose.yaml`); the job's user has no capability. `priority.jsonl` records
  what was set.

## The fault

The scenario's `CustomCommandAction`s run `case/trigger.sh` (through
`L4SI_FAULT_TRIGGER`), which sends `hpc-lost` and later `hpc-restored` to `injector.py`
over UDP on localhost. The injector freezes every HPC process: the ego pilot's
descendants except the CARLA bridge, scensim's vehicle agent and the launcher, plus the
HPC heartbeat. The zenoh router, the island, the stand-ins, the link mutator and the gate
run on.

- `cgroup`: cgroup v2 `cgroup.freeze` on a child of its own cgroup (or
  `L4SI_FREEZE_CGROUP`); t0 when `cgroup.events` reads `frozen 1`.
- `sigstop`: SIGSTOP to each process; t0 when every thread is stopped.
- `auto` (default) takes `cgroup` when a writable cgroup v2 hierarchy is there. The
  integration host's Docker runs cgroup v1 and the stack container mounts it read-only,
  so runs there use `sigstop`; the `listening` record of `injector.jsonl` names the method
  and why cgroup was not usable.

`frozen` records t0 (`t0_mono`, `t_wall`), the freeze latency and the last heartbeat
received before t0; `thawed` the thaw (`t1_mono`) and what asked for it. As a safety net
the injector thaws after `L4SI_FREEZE_MAX_S` (120 s) and whenever it is stopped.

## The link mutator

`link_mutator.py` relays HPC-link topics as serialized messages and, for a configured share
of them, drops the message, inverts one byte of its payload (never a padding byte: every
corruption changes what the island reads) or delays it by `delay_ms`. With
`L4SI_LINK_MUTATION` set, the attachment routes the HPC heartbeat through it
(`/l4si/hpc_link/si/in/heartbeat` to `/si/in/heartbeat`); `L4SI_LINK_TOPICS` names other
pairs. Each mutated message is a record of `link_mutator.jsonl`. `link_selftest.sh` checks
it on 2000 heartbeats, no stack needed: each share near its setting, and every message the
island side missed, read altered or got late is one the mutator dropped, corrupted or
delayed, and no other.

## Logs

Per run, in `runs/<run>/attachments/case/` (scensim's attachment `case`, `attach.sh`):

| File                                                                                                   | What                                                                                            |
| ------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------- |
| `injector.jsonl`, `vehicle_gate.jsonl`, `link_mutator.jsonl`, `*_standin.jsonl`, `hpc_heartbeat.jsonl` | one JSON object per event, `t_wall` and `t_mono` (CLOCK_MONOTONIC) on every one (`caselog.py`)  |
| `bag/`                                                                                                 | rosbag (mcap) of the HPC side and the island's outputs on the ego's zenoh graph; receive times  |
| `island_graph.json`                                                                                    | the island-side publishers of the island's topics at the run's start                            |
| `graph_check.json`                                                                                     | the preflight graph check: its verdict and every topic published by both the HPC and the island |
| `island.log`                                                                                           | the island's console during the run (`nros run`)                                                |
| `tier`                                                                                                 | host, board, external or none                                                                   |
| `judge-<name>.json`, `timeline.json`                                                                   | the judges' findings and the run's timeline                                                     |

Beside them, scensim's own: `result.json` (the scenario's verdict), `judges/<name>.json`
(each judge's verdict, beside it), `gap_trace/` (the simulator's pose and speed of the ego
per frame), `contacts/`, `logs/`.

## Judges

`judges.py`, run by scensim over each finished run. A failed judge is a finding: no run
is retried. A judge whose island node is not in the image says "not available"; it
passes once the node is there, with no change to the scenario or the judges. The fault
judges pass as "not applicable" in a run whose scenario injects no fault.

| Judge         | Passes when                                                                                                                                                                                         |
| ------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `expectation` | after t0 the island shows the expected chain: N2 FaultEvent `HPC_LIVENESS_LOST`, N8 FaultVerdict `HPC_LOST`, N3 IslandMode MRM, I7 MrmState MRM_OPERATING; each link seen, missing or not available |
| `outcome`     | the ego stands still after t0 within 0.75 m of its lateral position at t0, with no contact, under the island's commands (a stop by the bridge's timeout is named and fails)                         |
| `latch`       | the ego moves less than 0.5 m and stays under 0.1 m/s from the thaw to the run's end, and the island declared the HPC loss (otherwise not available: the stop is not the island's)                  |
| `timing`      | always: records detect (t0 to the fault event), decide (to the MRM mode) and command (to the first command in MRM) with RFC 9.2's budgets beside them, and writes `timeline.json`; never judged     |
| `gate`        | nothing reached the car before the gate armed, and it armed on the island's NORMAL; without the island, it never armed and the ego never moved while Autoware commanded motion                      |

## After the thaw, while the island does not latch

With no N2 and I7 in the host image the island raises no MRM, so the gate does not latch
and Autoware's first commands after the thaw reach the car. What Autoware does then
varies from run to run: its trajectory follower, frozen in DRIVE at about 8 m/s, wakes
to a car the bridge has stopped. When it leaves STOPPED within about a second (or never
enters it), it asks to start, the ADAPI motion pause it caused is lifted and the ego
drives off; when it stays STOPPED, the pause's stop hold (-1.5 m/s^2) keeps the ego
standing. The bag records the follower's state (`longitudinal/diagnostic`), the pause and
the start request, and the motion state, to tell the two apart. The scenario's verdict
does not depend on it; `latch` grades the island's hold once the island raises the loss.

## Preflight graph check

`graph.py` runs in the attachment once the stand-ins are up. It puts every node of the
ego's graph on a side (`sides.py`): the island (the image's nodes, listed by `island-up.sh`
before the stack starts, and the island stand-ins), the HPC (every other node, Autoware's
and the HPC heartbeat), or neither (the CARLA bridge, scensim's agent, the gate and the
test's tools). A topic with publishers on both sides ends the run in error (the
attachment exits 1), naming the topic and both publishers in `graph_check.json`.
Services are checked the same way by their servers (parameter services left out); a
client on the other side is the interface, not a collision. `graph_selftest.sh` checks
the check on a synthetic graph.

`report.py` turns the artifacts into the run page (`report.md`, the job summary): one
verdict table and one timeline per run. `scenario.sh` exits 1 when scensim passed the run
but a judge did not.
