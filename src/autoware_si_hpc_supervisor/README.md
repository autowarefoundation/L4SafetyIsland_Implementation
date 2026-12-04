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
arrival times, and the timer steps the logic at the P0 cycle.

- A heartbeat is **fresh** when its sequence advanced and its latency (arrival
  minus stamp) is within `heartbeat_max_latency_ms`. A repeated, stuck or
  backwards sequence is not fresh. Once the loss is declared, any sequence but
  the last one is fresh again, so a restarted HPC can return.
- The HPC is **alive** while the last fresh heartbeat arrived less than
  `heartbeat_timeout_ms` ago. With a 100 Hz heartbeat and the P0 tick, three
  missed heartbeats are detected within 30 ms of the first miss.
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

The availability is computed on every step, also with the HPC silent. Its
other fields are fixed by what runs on the island: `stop` (`I5`) and
`emergency_stop` (`I6`) are true; `comfortable_stop` (planned on the HPC),
`pull_over` (`N18`), `local` (`N23`) and `remote` (`N21`) are false until those
nodes exist.

## Inputs / Outputs

### Input

| Name                      | Type                                            | Description                               |
| :------------------------ | :---------------------------------------------- | :---------------------------------------- |
| `/si/verified/heartbeat`  | `autoware_safety_island_msgs/msg/HpcHeartbeat`  | `H7` heartbeat, through `N1` (B7), 100 Hz |
| `/si/verified/capability` | `autoware_safety_island_msgs/msg/HpcCapability` | `H2` capability vector, through `N1` (B7) |

### Output

| Name                       | Type                                         | Description                                                                  |
| :------------------------- | :------------------------------------------- | :--------------------------------------------------------------------------- |
| `/si/internal/fault_event` | `autoware_safety_island_msgs/msg/FaultEvent` | `HPC_LIVENESS_LOST`, `HPC_COMMAND_INVALID` to `N8` (D3), severity `HPC_LOST` |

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

- **Not in the images' node set yet.** With this node's launch file included
  in `system.launch.xml`, the host images build and run it, but the cross
  images (`host_freertos`, `s32z2`) fail their entity-census check: nano-ros
  0.6.0-nros11 reads only the first `*.contract.yaml` of the resolved model,
  so the placeholders' rows in `system.contract.yaml` go unseen. The include
  and its `system.toml` component row land once nano-ros reads every contract
  of the tree. The phantom `availability` and `velocity_status` rows below
  then need a census waiver or their endpoints.
- **The availability is not published yet.** `tier4_system_msgs`, the package
  of `OperationModeAvailability`, is not on the images' message path; the
  step function computes the value every cycle and the harness tests check
  it. Publishing it comes with that package (the `I7` port, #6).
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
- The vehicle status input of the contract (badge V) is for WP7 and is not
  subscribed yet.

## Build and test

```bash
cargo test -p si-nodes hpc_supervisor            # the step function
cargo test -p si-platform-host --test hpc_loss   # D1 scenarios with the HPC stub
nros build host    # once the node is in system.launch.xml (see above)
```
