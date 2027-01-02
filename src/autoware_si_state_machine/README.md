# autoware_si_state_machine

## Purpose

Island node `N3` `si_state_machine` (design V1.0 sections 3.2, 5.3 and 6.1,
[WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 4): the
island safety state machine and the single owner of island mode. It reads
`N8`'s fault verdict (D13) and the vehicle status, and publishes `IslandMode`
to `I2` (D15) and `I7` (D16, the MRM request), `IslandState` (badge H) and
the route state to `I5`.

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

### Route state

`I5` keeps Autoware's auto-park condition: gear P after 1 s at standstill,
only while the route state is `UNSET` or `ARRIVED`. `N3` knows when the
vehicle is to be secured, so it owns the island's route state: `UNSET` in
`SAFE_STOP`, `UNKNOWN` in every other mode, on every step (the verdict and
the 100 Hz tick), stamped as the step's `IslandMode`. A move out of
`SAFE_STOP` (a new `BLACKOUT` verdict) sends `UNKNOWN` in the cycle of the
transition. In the idle modes `I5` holds the vehicle on the brakes without
parking (issue #140).

### Stop request

`I2` keeps the requested operation mode, autonomous after a drive, and tries
it first, so in `SAFE_STOP` it picks the emergency stop and `I6` keeps the
vehicle. `N3` owns the island mode, so it requests operation mode `STOP`
from `I2` (`change_operation_mode`, issue #145): once on each entry into
`SAFE_STOP`, never in another mode. A refused or unanswered request is sent
again; each is waited for 100 ms and an entry sends at most 3, then `N3`
gives up until the next entry (`StopRequestConfig::WP3`). A request is not
withdrawn on leaving `SAFE_STOP`: `I2` admits only the emergency stop in
`EMERGENCY_STOP`.

The step function produces the request (`StateMachineOutput::request_stop`)
and takes `I2`'s answer as an input. The package sends it through a service
client that never blocks the node: the reply, a refusal, a timeout (the
contract's `cli.change_operation_mode.timeout`, 100 ms) or a failed send
runs the `stop_reply` callback, which hands the answer to the next step. A
retry the step asks for while the previous request is still in flight is
sent when that request's answer arrives.

## Inputs / Outputs

### Input

| Name                              | Type                                           | Description                                                         |
| :-------------------------------- | :--------------------------------------------- | :------------------------------------------------------------------ |
| `/si/internal/fault_verdict`      | `autoware_safety_island_msgs/msg/FaultVerdict` | `N8`'s verdict (D13); steps the machine at once                     |
| `/si/in/odd_status`               | `autoware_safety_island_msgs/msg/OddStatus`    | The HPC's declared domain, E2E checked in the transport: road class |
| `/vehicle/status/velocity_status` | `autoware_vehicle_msgs/msg/VelocityReport`     | From `I16` (badge V): the standstill, `I5`'s stop check             |

The step function also takes `I2`'s answer to the stop request and the
inputs of later milestones, which this package does not bind yet: `N16`'s corridor (C16, stubbed invalid), `N18`'s
refuge (D9), `N2`'s recovery verdict (D2) and `N19`'s ODD verdict (C24).

### Output

| Name                       | Type                                          | Description                                                                     |
| :------------------------- | :-------------------------------------------- | :------------------------------------------------------------------------------ |
| `/si/internal/island_mode` | `autoware_safety_island_msgs/msg/IslandMode`  | The mode, to `I2` (D15) and `I7` (D16), on every verdict and at 100 Hz          |
| `/si/out/state`            | `autoware_safety_island_msgs/msg/IslandState` | Mode, fault code, authority, blackout, `T_hold` left, latched road class; 50 Hz |
| `/planning/route_state`    | `autoware_planning_msgs/msg/RouteState`       | To `I5`: `UNSET` in `SAFE_STOP`, else `UNKNOWN`; with every `IslandMode`        |

### Service client

| Name                                           | Type                                           | Description                                         |
| :--------------------------------------------- | :--------------------------------------------- | :-------------------------------------------------- |
| `/system/operation_mode/change_operation_mode` | `autoware_system_msgs/srv/ChangeOperationMode` | `I2`: operation mode `STOP` on entering `SAFE_STOP` |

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

- **In the images the mode stays `STANDBY`.** Engagement needs a valid
  `OddStatus`, which `N1` does not forward yet, and `N8` has no source that
  reports a fault, so a missing HPC changes nothing.
- **Standstill is `I5`'s stop check.** The last velocity report is below
  1e-3 m/s and at most 1 s old. `I16` is not built yet, so `EMERGENCY_STOP`
  and `MRM_EXECUTE` hold on the images; the host test
  `host_test_route_state` scripts the vehicle status.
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
nros run autoware_safety_island_bringup:host_test_route_state --expect "route_state_script: PASS"
```
