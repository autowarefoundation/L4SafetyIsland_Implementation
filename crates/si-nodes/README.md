# si-nodes

## Purpose

Node logic of the new island nodes (`N*`) as pure step functions.

## Contents

- The `StepNode` trait: `step(&mut self, input, now) -> output`.
- `actuator_supervisor`: `N9` `si_actuator_supervisor`, the actuators
  against the command
  ([src/autoware_si_actuator_supervisor](../../src/autoware_si_actuator_supervisor/README.md)).
- `fault_manager`: `N8` `si_fault_manager`, the single fault verdict, its
  source ports, fault tree and reaction table
  ([src/autoware_si_fault_manager](../../src/autoware_si_fault_manager/README.md)).
- `hpc_supervisor`: `N2` `si_hpc_supervisor`, HPC liveness and availability
  ([src/autoware_si_hpc_supervisor](../../src/autoware_si_hpc_supervisor/README.md)).
- `mrm_planner`: `N7` `si_mrm_planner`, the bounded MRM trajectory and its
  deceleration ramp
  ([src/autoware_si_mrm_planner](../../src/autoware_si_mrm_planner/README.md)).
- `state_machine`: `N3` `si_state_machine`, the island safety state machine
  over `si_core::island_mode`
  ([src/autoware_si_state_machine](../../src/autoware_si_state_machine/README.md)).
- `time_quality_monitor`: `N12` `si_time_quality_monitor`, time-base
  validity from the gPTP sync state
  ([src/autoware_si_time_quality_monitor](../../src/autoware_si_time_quality_monitor/README.md)).
- `vehicle_state_estimator`: `N4` `si_vehicle_state_estimator`, the island's
  own ego state and the odometry cross-check
  ([src/autoware_si_vehicle_state_estimator](../../src/autoware_si_vehicle_state_estimator/README.md)).

## Design notes

A node here does no I/O, makes no RTOS call and names no middleware type (ARCHITECTURE.md rule 2). Its nano-ros node package under `src/` owns the endpoints and calls `step` from its callbacks, so the logic is tested on the host with plain `cargo test`.

## Build and test

```bash
cargo test -p si-nodes
cargo test -p si-nodes --test state_machine_properties   # N3 property tests
cargo test -p si-nodes --test mrm_planner_properties     # N7 property tests
```
