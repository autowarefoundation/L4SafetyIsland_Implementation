# si-core

## Purpose

The island state machine (design section 3.2), the `v_hold` ramp, timers and fault bookkeeping.

## Contents

- `fault_code`: the `N8` fault-code table of WP3 (WP0-WP3-SafetyFloor.md
  section 1.2): each code's number, name, reporting node and edge. The
  numbers come from the `CODE_*` constants of
  `src/autoware_safety_island_msgs/msg/FaultEvent.msg`;
  `platforms/host/tests/fault_code_table.rs` fails when the two disagree.
- `dtc`: the `N8` DTC store: one entry per fault code with its occurrence
  count and, for `SENSING_BLACKOUT`, the lower-ranked sensors still valid; a
  fixed, checksummed record encoding; and the `DtcStore` trait each platform
  implements to keep the entries in non-volatile memory.

WP3 (`N3` si_state_machine) adds the rest.

## Design notes

Pure logic, `no_std`, no heap after init.

## Build and test

```bash
cargo test -p si-core
```
