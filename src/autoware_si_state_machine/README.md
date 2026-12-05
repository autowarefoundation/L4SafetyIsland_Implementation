# autoware_si_state_machine

## Purpose

Island node `N3` `si_state_machine` (design V1.0 sections 3.2, 5.3 and 6.1,
[WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 4): the
island safety state machine and the single owner of island mode. It reads
`N8`'s fault verdict (D13) and publishes `IslandMode` to `I2` (D15) and `I7`
(D16, the MRM request) and `IslandState` (badge H).

## Inner-workings / Algorithms

The machine is data, `si_core::island_mode::TRANSITIONS`; the node logic is
`si_nodes::state_machine::StateMachine`, a pure step function. This package
binds it to nano-ros endpoints.

```text
BOOT -> SELF_TEST -> STANDBY -> ADS_ACTIVE
ADS_ACTIVE -> DEGRADED (B1) | LANE_KEEP_HOLD (B2) | MRM_PREPARE (bounded stop)
DEGRADED -> ADS_ACTIVE (B1 held) | LANE_KEEP_HOLD (B2) | MRM_PREPARE
LANE_KEEP_HOLD -> ADS_ACTIVE (N2 recovery) | MRM_PREPARE (T_hold, B3) | EMERGENCY_STOP (T_hold, no B3; lane lost)
MRM_PREPARE -> MRM_EXECUTE -> MRM_COMPLETE -> SAFE_STOP
every mode but EMERGENCY_STOP -> EMERGENCY_STOP (BLACKOUT verdict, no guard)
EMERGENCY_STOP -> SAFE_STOP (standstill), and nothing else
```

Each step turns the inputs into events and tests them in a fixed order,
capability loss first (`BLACKOUT` verdict), then executor loss (`HPC_LOST`),
then situation (`DEGRADE`, deadlines, recovery), as design V1.0 section 3.2
orders them. The first event that has a row from the current mode, with its
guard holding, is taken; at most one transition per step.

- **B4.** The `BLACKOUT` verdict (sensing blackout, or the actuators not
  tracking) has an unguarded row into `EMERGENCY_STOP` from every other mode.
  `EMERGENCY_STOP` leaves only for `SAFE_STOP`, at standstill, whatever else
  returns.
- **Guards.** The B1, B2 and B3 guards are evaluated from their inputs (HPC
  alive; the camera corridor of `N16`'s snapshot; and `N18`'s refuge) and
  stubbed false in WP3, so HPC loss takes the bounded stop: `MRM_PREPARE`
  for one cycle, `MRM_EXECUTE` until standstill, `MRM_COMPLETE` for one
  cycle, then `SAFE_STOP`. A `DEGRADE` verdict without B1 takes the same
  stop.
- **One-way.** Nothing climbs out of the stops. The only edges back up to
  `ADS_ACTIVE` are B2's hand-back on `N2`'s recovery verdict and B1's return
  once the narrower domain held, both behind guards closed in WP3.
- **B2 timer and ODD latch.** `N3` owns `T_hold` (`hold_budget_ms`) and
  latches the road class of the HPC's declared domain on entry to
  `LANE_KEEP_HOLD`.
- **Engagement.** `STANDBY -> ADS_ACTIVE` needs the HPC engaged and no fault
  raised.

## Inputs / Outputs

### Input

| Name                         | Type                                           | Description                                         |
| :--------------------------- | :--------------------------------------------- | :-------------------------------------------------- |
| `/si/internal/fault_verdict` | `autoware_safety_island_msgs/msg/FaultVerdict` | `N8`'s verdict (D13); steps the machine at once     |
| `/si/verified/odd_status`    | `autoware_safety_island_msgs/msg/OddStatus`    | The HPC's declared domain, through `N1`: road class |

The step function also takes the inputs of later milestones, which this
package does not bind yet: `N16`'s corridor (C16, stubbed invalid), `N18`'s
refuge (D9), `N2`'s recovery verdict (D2), `N19`'s ODD verdict (C24) and the
vehicle's standstill.

### Output

| Name                        | Type                                          | Description                                                                     |
| :-------------------------- | :-------------------------------------------- | :------------------------------------------------------------------------------ |
| `/si/internal/island_mode`  | `autoware_safety_island_msgs/msg/IslandMode`  | The mode, to `I2` (D15) and `I7` (D16), on every verdict and at 100 Hz          |
| `/si/internal/island_state` | `autoware_safety_island_msgs/msg/IslandState` | Mode, fault code, authority, blackout, `T_hold` left, latched road class; 50 Hz |

Rates and path budgets are in the node's contract,
[si_state_machine.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_state_machine.contract.yaml).

## Parameters

Declared once in [schema/si_state_machine.schema.json](schema/si_state_machine.schema.json),
defaults in [config/si_state_machine.param.yaml](config/si_state_machine.param.yaml);
the bringup's branch files set them (`config/<branch>/si_state_machine.param.yaml`).

| Name             | Type    | Description                                                  |
| :--------------- | :------ | :----------------------------------------------------------- |
| `hold_budget_ms` | integer | B2's hold budget `T_hold`, 8000-15000 ms. PROVISIONAL: 10000 |

## Assumptions / Known limits

- **Not in the images' node set yet**, for the reason `N2` and `N8` are not:
  nano-ros 0.6.0-nros11 reads only the first `*.contract.yaml` of the
  resolved model, so the cross images fail their entity census (nano-ros
  #5308).
- **Standstill is not bound.** It comes from the vehicle status (badge V) or
  `N4`'s odometry, whose message packages are not on the images' message
  path yet; until then `EMERGENCY_STOP` and `MRM_EXECUTE` hold on the images.
  The harness tests script it.
- **Engagement is PROVISIONAL.** The HPC link carries no operation mode
  (design V1.0 section 8.1), so the package takes the HPC as engaged once it
  declares a domain with a valid geofence.
- **Self-test is PROVISIONAL.** The island self-test is not specified; it
  passes on the first step.
- `IslandState`'s corridor source, lateral deviation and the `v_odd`,
  `v_hold` and `v_entry` speeds are left zero: they belong to `N5` and `N7`.

## Build and test

```bash
cargo test -p si-core island_mode                        # the transition table
cargo test -p si-nodes state_machine                     # the step function
cargo test -p si-nodes --test state_machine_properties   # random fault sequences
cargo test -p si-platform-host --test state_machine      # D1 scenarios with N8
```
