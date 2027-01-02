# autoware_si_fault_manager

## Purpose

Island node `N8` `si_fault_manager` (design V1.0 sections 6.1 and 8.5,
[WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 4): the
single fault verdict. It collects every fault source of the island, applies a
static fault tree and reaction table, publishes one `FaultVerdict` for `N3`
(D13) and `I2` (D14), and keeps the DTC store (badge R).

## Inner-workings / Algorithms

The logic is `si_nodes::fault_manager::FaultManager`, a pure step function in
`crates/si-nodes`; the DTC types and the `DtcStore` port are in
`si_core::dtc`. This package binds the logic to nano-ros endpoints.

**Source ports.** The node is a hub built with all of its ports declared
(PLAN-S32Z2.md section 2.3). `PORTS` lists them, highest priority first:

| Port      | Edge | `FaultEvent.source`  | Producer in WP3 |
| :-------- | :--- | :------------------- | :-------------- |
| FSI line  | A12  | (a line, no message) | connected       |
| `N1`      | B15  | 1                    | connected       |
| `N2`      | D3   | 2                    | connected       |
| `N9`      | D22  | 9                    | connected       |
| `N17`     | C20  | 17                   | connected       |
| `N4`      | none | 4                    | connected       |
| `I9`      | none | 109                  | connected       |
| `N16`     | C19  | 16                   | none yet        |
| `I19`     | C21  | 119                  | none yet        |
| `I20`     | C22  | 120                  | none yet        |
| `N5`      | D6   | 5                    | none yet        |
| `I8`      | D18  | 108                  | none yet        |
| `N21/N23` | none | 21, 23               | none yet        |

A report from a port with no producer yet is refused and logged; it never
sets a verdict. So is a report from an unknown source, or one whose code the
port may not raise.

**Fault tree and reaction table.** `REACTION_TABLE` is data: each row is a
code, the port allowed to raise it, and its reaction. The verdict is the most
severe raised row; a tie goes to the port that comes first above, so the FSI
line wins every tie.

| Code                        | Port  | Reaction                         | Verdict severity |
| :-------------------------- | :---- | :------------------------------- | :--------------- |
| `FSI_SOC_ERROR`             | FSI   | take authority (PROVISIONAL)     | `HPC_LOST`       |
| `E2E_VERIFY_FAIL`           | `N1`  | record only                      | `NONE`           |
| `TIME_BASE_INVALID`         | `N1`  | degrade (PROVISIONAL)            | `DEGRADE`        |
| `HPC_LIVENESS_LOST`         | `N2`  | take authority                   | `HPC_LOST`       |
| `HPC_COMMAND_INVALID`       | `N2`  | take authority (PROVISIONAL)     | `HPC_LOST`       |
| `ACTUATOR_NOT_TRACKING`     | `N9`  | emergency stop (B4)              | `BLACKOUT`       |
| `SENSING_BLACKOUT`          | `N17` | emergency stop (B4)              | `BLACKOUT`       |
| `ODOMETRY_DIVERGED`         | `N4`  | degrade (PROVISIONAL)            | `DEGRADE`        |
| `NOMINAL_CONTROLLER_FAILED` | `I9`  | degrade                          | `DEGRADE`        |
| `SENSING_BLACKOUT`          | `N16` | emergency stop (B4), no producer | `BLACKOUT`       |

`SENSING_BLACKOUT` is B4's code alone. The in-lane stop that B3 degrades to
when no refuge is found gets its own code and row with the pull-over (WP6),
so the two stay separable in the DTC store and in the HARA (design V1.0
section 3.1, B4).

`NOMINAL_CONTROLLER_FAILED` is a failed solve of the nominal controller:
`I10`'s OSQP solve stopped at its iteration cap or time budget, and `I9`
reports it (design V1.0 section 4.2, issue #157). The degrade is for `I2` to
select the fallback tier; until a fallback mode exists (#10), `I2` admits
none, and `I9`'s own stop command is the only reaction.

A raised row stays raised for the drive cycle: leaving a reaction is `N3`'s
decision, not a fault that went quiet.

**FSI line.** The line is read first on every step and cannot be crowded out
by reports. The step runs on the event that raises it, so its verdict leaves
on that step, inside the section 9.2 FSI budget of 1 ms.

**DTCs.** A raise updates the code's DTC once per drive cycle: the reporting
source, the number of drive cycles it was raised in, and the time. A
`SENSING_BLACKOUT` DTC also names the lower-ranked sensors (`SensorValidity`)
still valid when the blackout was declared. The step returns the changed
entries; the platform writes them through `si_core::DtcStore` and reads the
table back at boot, when every entry becomes inactive for the new cycle.

## Inputs / Outputs

### Input

| Name                           | Type                                             | Description                                          |
| :----------------------------- | :----------------------------------------------- | :--------------------------------------------------- |
| `/si/internal/fault_event`     | `autoware_safety_island_msgs/msg/FaultEvent`     | Every source's reports, told apart by `source`       |
| `/si/internal/sensor_validity` | `autoware_safety_island_msgs/msg/SensorValidity` | `N17`'s validity per sensor, for the blackout record |
| FSI `SOC_ERROR`                | GPIO (design V1.0 section 8.5)                   | Not bound by this package yet, see below             |

### Output

| Name                         | Type                                           | Description                                           |
| :--------------------------- | :--------------------------------------------- | :---------------------------------------------------- |
| `/si/internal/fault_verdict` | `autoware_safety_island_msgs/msg/FaultVerdict` | The verdict, on every report and at 100 Hz (D13, D14) |

Rates and path budgets are in the node's contract,
[si_fault_manager.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_fault_manager.contract.yaml).

## Parameters

None. The ports, the fault tree and the reaction table are data in
`si_nodes::fault_manager`, reviewed as code.

## Assumptions / Known limits

- **In the images only `N2` reports.** `N1`, `N9` and `N17` are not in
  `system.launch.xml`, so only `N2`'s `HPC_LIVENESS_LOST` and
  `HPC_COMMAND_INVALID` move the verdict.
- **The FSI line is not bound.** It is a GPIO of the S32Z2 board; its driver
  belongs in `platforms/s32z2` and sets `FaultManagerInput::fsi_soc_error`.
  The step function and its tests already treat it.
- **DTCs are not persisted on the images yet.** The package logs every
  changed entry; the S32Z2 `DtcStore` (non-volatile memory) comes with the
  board's flash driver. The host has a file-backed store
  (`si_platform_host::FileDtcStore`), and the harness tests persist through
  it.

## Build and test

```bash
cargo test -p si-nodes fault_manager                 # the step function
cargo test -p si-core dtc                            # DTC records
cargo test -p si-platform-host --test fault_manager  # harness scenarios, DTC persistence
```
