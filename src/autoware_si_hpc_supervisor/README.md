# autoware_si_hpc_supervisor

## Purpose

Island node `N2` `si_hpc_supervisor` (design V1.0 section 6.1,
[WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 3): decides
whether the HPC is alive and in time, and from that the island-local
`OperationModeAvailability` that `I7` `mrm_handler` acts on (D1). It reports
`HPC_LIVENESS_LOST` and `HPC_COMMAND_INVALID` to `N8` (D3). It is the detector
of the hazard `hpc_loss` (design V1.0 section 9.2).

## Inner-workings / Algorithms

The logic is `si_nodes::hpc_supervisor::HpcSupervisor`, a pure step function
in `crates/si-nodes`. This package binds it to nano-ros endpoints: the
subscriptions keep the newest heartbeat and capability vector with their
arrival times, and the timer steps the logic at the P0 cycle and publishes
its outputs.

- A heartbeat is **fresh** when its sequence advanced and its latency (arrival
  minus stamp) is within `heartbeat_max_latency_ms`. A repeated, stuck or
  backwards sequence is not fresh. Once the loss is declared, any sequence but
  the last one is fresh again, so a restarted HPC can return.
- The HPC is **alive** while the last fresh heartbeat arrived less than
  `heartbeat_timeout_ms` ago. A silent heartbeat is acted on when the
  subscription's requested deadline, the same timeout, passes: the image keeps
  it and runs the step then (`declare_hpc_lost`, mechanism `qos`), not at the
  next P0 tick. A heartbeat that keeps arriving but is not fresh (a stuck
  sequence, too late) does not end the deadline; the tick finds it.
- **Detection within design V1.0 section 9.2's 30 ms (three missed 100 Hz
  heartbeats).** The budget runs from the first missed heartbeat (section
  3.2, B2: "from first heartbeat miss"), 10 ms after the last one that
  arrived. The 30 ms timeout, counted from that last heartbeat, ends 20 ms
  after the first miss, which leaves 10 ms of the stage for the hop, the take
  of the message and one kernel tick (#167). That margin is PROVISIONAL until
  a measurement on the board.
- A supervised **stream** (the capability vector) is in contract while its
  last frame within its latency budget arrived less than its gap budget ago.
- **Availability.** After boot and after every loss, the HPC must stay alive
  and in contract for `qualification_window_ms` before `autonomous` is offered.
  A single late or stale frame changes nothing; only a silence past a budget
  does.

| State        | Meaning                                       | `autonomous` |
| :----------- | :-------------------------------------------- | :----------- |
| `Unknown`    | No fresh heartbeat since boot                 | false        |
| `Qualifying` | Alive and in contract, inside the window      | false        |
| `Available`  | Alive and in contract for the whole window    | true         |
| `Invalid`    | Alive, but a stream is out of contract        | false        |
| `Lost`       | No fresh heartbeat for `heartbeat_timeout_ms` | false        |

Every step evaluates the state from liveness first, then the streams, then the
window. Entering `Lost` raises `HPC_LIVENESS_LOST` and entering `Invalid`
raises `HPC_COMMAND_INVALID`, each once per episode, and only for an HPC that
was `Available` before; reaching `Available` again closes the episode. An HPC
still coming up at boot is not a fault.

The availability is published on every step, also with the HPC silent, never
seen, or the node without a configuration: `I7` acts on nothing, not even on
`N3`'s `EMERGENCY_STOP`, before the first one arrives. The step that declares
the loss publishes the availability without `autonomous` and the fault
together. Its other fields are fixed by what runs on the island: `stop`
(`I5`) and `emergency_stop` (`I6`) are true; `comfortable_stop` (planned on
the HPC), `pull_over` (`N18`), `local` (`N23`) and `remote` (`N21`) are false
until those nodes exist.

## Inputs / Outputs

### Input

| Name                | Type                                            | Description                                               |
| :------------------ | :---------------------------------------------- | :-------------------------------------------------------- |
| `/si/in/heartbeat`  | `autoware_safety_island_msgs/msg/HpcHeartbeat`  | `H7` heartbeat (B7), E2E checked in the transport, 100 Hz |
| `/si/in/capability` | `autoware_safety_island_msgs/msg/HpcCapability` | `H2` capability vector (B7), E2E checked in the transport |

### Output

| Name                                  | Type                                              | Description                                                                  |
| :------------------------------------ | :------------------------------------------------ | :--------------------------------------------------------------------------- |
| `/system/operation_mode/availability` | `tier4_system_msgs/msg/OperationModeAvailability` | The island-local availability to `I7` (D1), 100 Hz                           |
| `/si/internal/fault_event`            | `autoware_safety_island_msgs/msg/FaultEvent`      | `HPC_LIVENESS_LOST`, `HPC_COMMAND_INVALID` to `N8` (D3), severity `HPC_LOST` |

The availability is stamped with ROS time, as in Autoware: nano-ros times a
subscription's `max_latency` against that clock.
`I7` itself does not read the stamp; it ages the message from its arrival, on
its node clock, which is ROS time too. The fault is stamped with the island's
monotonic time.

Rates, the age bound of the heartbeat and the path budgets are in the node's
contract,
[si_hpc_supervisor.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_hpc_supervisor.contract.yaml);
the checker holds `heartbeat_timeout_ms` against the `hpc_loss` budget.

## Parameters

Declared once in [schema/si_hpc_supervisor.schema.json](schema/si_hpc_supervisor.schema.json),
defaults in [config/si_hpc_supervisor.param.yaml](config/si_hpc_supervisor.param.yaml);
the bringup's branch files set them (`config/<branch>/si_hpc_supervisor.param.yaml`).

| Name                        | Type    | Description                                                       |
| :-------------------------- | :------ | :---------------------------------------------------------------- |
| `heartbeat_timeout_ms`      | integer | Silence after the last fresh heartbeat that declares the HPC lost |
| `heartbeat_max_latency_ms`  | integer | Latency budget of a heartbeat                                     |
| `capability_max_gap_ms`     | integer | Longest silence of the capability vector: its minimum rate        |
| `capability_max_latency_ms` | integer | Latency budget of a capability vector                             |
| `qualification_window_ms`   | integer | Time alive and in contract before `autonomous` is offered         |

A missing or invalid parameter leaves the node without a configuration: it then never
offers `autonomous` and logs an error.

## Assumptions / Known limits

- **In the deployment images with `I7`.** `system.launch.xml` includes this
  node before `I7`; the host image `host_test_hpc_loss` runs the two with a
  script.
- **The availability is one cycle old at `I7`'s check.** The two 10 ms ticks
  are due in the same pass of the executor, and nano-ros dispatches the
  message in the next pass, so `I7` checks the age of the previous one. The
  launch order (`N2` before `I7`) does not change that on the pinned
  nano-ros.
- **Latency is not checked on the images yet.** A stamp is comparable with
  the island's arrival time only on the time base `N12` validates
  (#24); until then the package passes no stamp and the step function skips
  the latency check. The harness tests run it with stamps.
- **Only the capability vector is a supervised stream.** The step function
  takes any number of streams; the per-topic arrival times of the other
  section 8.1 topics come from `N1` (#25), which has no message for them yet.
- The heartbeat's `self_test` and the capability vector's content are not
  evaluated; compliance supervision (WP7, #50) and the recovery verdict to
  `N3` (D2, WP9) extend the same state evaluation.
- The vehicle status input (badge V) comes with compliance supervision
  (WP7, #50): neither the contract nor the package has it yet.

## Build and test

```bash
cargo test -p si-nodes hpc_supervisor            # the step function
cargo test -p si-platform-host --test hpc_loss   # D1 scenarios with the HPC stub
nros run autoware_safety_island_bringup:host_test_hpc_loss --expect "hpc_loss_script: PASS"   # with I7
```
