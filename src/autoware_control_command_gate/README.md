# autoware_control_command_gate

## Overview

This package subscribes to multiple commands, selects one and publish it.
Here, unless otherwise specified, command refers to a set of four commands: control, gear, turn_indicators, and hazard_lights.
Each command input is identified as a command source, an arbitrary string.
The node also applies a nominal filter to the selected commands to correct for obvious abnormal values.

![dataflow](./doc/dataflow.drawio.svg)

## Requirements

- Functional
  - Subscribe to multiple commands as command source.
  - Generate a builtin stop command as command source.
  - Select one from the command sources and publish it.
  - Filter abnormal values in the command selected.
  - Filter the command selected smoothly on mode transition when requested.
  - Support parking mode for humans to explicitly stop the vehicle (T.B.D.).
- Safety
  - Detect timeouts for each command source.
  - Select builtin stop when selected command source is not available.

## On the safety island

This is Autoware's `control_command_gate` from autoware_universe 0.53.2
(Autoware 2.1.0), node `I1` of the safety island, partition P0 (design V1.0
sections 4.1, 9.1 and 10.4): the arbiter and the last stage before the
vehicle. It runs on nano-ros's rclcpp-compatible C++ API. The bringup's
`launch/nodes/control_command_gate.launch.xml` launches it, and
`launch/nodes/control_command_gate.contract.yaml` states its endpoints,
rates and age limits.

As in Autoware, the gate does not rank the sources itself: `I3` selects one
(`SelectCommandSource`, D21) and the gate forwards that source's commands
through its filter. The rank order of section 10.4 is the static decision
table of `I2`, fixed at build time. The gate refuses a source that is not
declared or is timed out, and falls to its built-in stop (rank 5) when the
selected source times out.

### Command sources

Every source of section 10.4 is declared now (docs/PLAN-S32Z2.md section
2.3). A source with no publisher is timed out, so the gate never selects it.

| Id  | Name             | Rank (10.4) | Control                 | Gear, turn indicators, hazard lights | State    |
| :-- | :--------------- | :---------- | :---------------------- | :----------------------------------- | :------- |
| 12  | `main`           | 1 nominal   | `I9` (E1)               | the HPC's, through `N1` (E3)         | WP3      |
| 13  | `local`          | 2 external  | `N23` (B6)              | `N23`                                | reserved |
| 14  | `remote`         | 2 external  | `N21` through `N1` (E2) | the same                             | reserved |
| 22  | `fallback`       | 3 fallback  | `I13` (E7)              | `N7` (E6)                            | reserved |
| 21  | `emergency_stop` | 4 emergency | `I6` (E8)               | `I7` (E9)                            | WP3      |
| 11  | `stop`           | stop mode   | `I5` (E10)              | `I5` (E10)                           | WP3      |
| 1   | `builtin`        | 5 built-in  | the gate, 10 Hz         | the gate: hazard lights on           | always   |

`22` is the island's own source id; Autoware's command modes route their
fallback behaviours through `main`. `E4` (`I14`'s gear) is `main`'s gear
input once `I14` is built; until then `main` takes the HPC's gear (E3).
`E5` (`N10`'s envelope) is no command source: in section 10.4 `N10` acts in
validation, before the gate.

### Parameters

`config/control_command_gate.param.yaml` holds the island's values:

| Parameter                                                                        | Autoware | Island    | Why                                                                                                   |
| :------------------------------------------------------------------------------- | :------- | :-------- | :---------------------------------------------------------------------------------------------------- |
| `inputs`, `inputs_names`                                                         | 5        | 6 sources | Every source of section 10.4, above                                                                   |
| `rate`                                                                           | 10 Hz    | 100 Hz    | The P0 cycle (section 9.1); the selected source's timeout is acted on at this tick                    |
| `diag_timeout_warn_duration`                                                     | 1.0 s    | 0.05 s    | PROVISIONAL                                                                                           |
| `diag_timeout_error_duration`                                                    | 2.0 s    | 0.1 s     | PROVISIONAL: three periods of the slowest connected source (`I9`, 33 Hz, E1) before the built-in stop |
| `diagnostic_updater.period`                                                      | 0.5 s    | 0.01 s    | The timeout is evaluated by the diagnostic task, so its period adds to the detection; one P0 cycle    |
| `wheel_base`                                                                     | vehicle  | 2.79 m    | PROVISIONAL: Autoware's sample vehicle until the vehicle's own description                            |
| `stop_hold_acceleration`, `emergency_acceleration`, `moderate_stop_acceleration` | set      | removed   | The compatibility interfaces are not ported (below)                                                   |

The filter tables and `builtin_emergency_acceleration` are Autoware's.

### Not in the deployment images yet

The host test image `host_test_control_command_gate` runs this node;
`system.launch.xml` does not include it. The pinned nano-ros
(nightly-2026-12-12) takes the entity census of a cross image for at most
four nodes (nano-ros #6518).

### Deviations from Autoware

Each change and why. A nano-ros gap is reported to nano-ros; the change here
lasts until the gap is closed. `src/stopgap/` holds the Autoware code the
island does not have yet, copied unchanged but where noted.

| Change                                                                                                                                                                                                     | Why                                                                                                                                                                                                                                                          |
| :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The constructor takes `rclcpp::NodeHandle`; `RCLCPP_COMPONENTS_REGISTER_NODE` is dropped                                                                                                                   | nano-ros gap: its image entry constructs a component as `Class(rclcpp::NodeHandle)`                                                                                                                                                                          |
| `CMakeLists.txt`: `ament_cmake_auto` and `nros_components_register_node` with the literal target name, instead of `autoware_package()` and the agnocast registration; `src/` is a public include directory | nano-ros gap: nano-ros builds ament packages; its metadata probe takes the target literally and includes the header named in the registration                                                                                                                |
| The executable is `control_command_gate`, not `control_command_gate_node`                                                                                                                                  | nano-ros gap: its metadata probe names the node after the executable, so the contract would not apply to it                                                                                                                                                  |
| The keys of `inputs_names` are quoted in the parameter file                                                                                                                                                | nano-ros gap: integer keys of a parameter file are dropped                                                                                                                                                                                                   |
| `#include <optional>` in four headers, `#include <cmath>` in `subscription.cpp`                                                                                                                            | nano-ros gap: nano-ros's `rclcpp.hpp` does not bring them in, as rclcpp's does                                                                                                                                                                               |
| `RCLCPP_ERROR_STREAM_THROTTLE` is `RCLCPP_ERROR_THROTTLE` with a format                                                                                                                                    | nano-ros gap: no `_STREAM_THROTTLE` macros                                                                                                                                                                                                                   |
| `diag_.setPeriod(...)` from the parameter `diagnostic_updater.period`                                                                                                                                      | nano-ros gap: Autoware's `diagnostic_updater::Updater` declares and reads that parameter itself                                                                                                                                                              |
| `wheel_base` is declared directly, instead of through `autoware_vehicle_info_utils`                                                                                                                        | The island has no `autoware_vehicle_info_utils` yet (it comes with `I9`-`I12`, docs/design/asi-reuse.md); the gate reads only the wheel base, by the same name                                                                                               |
| `src/stopgap/autoware/motion_utils/vehicle/vehicle_state_checker.*`: `VehicleStopChecker` from autoware_core 1.10.0, without `VehicleArrivalChecker`                                                       | The island has no `autoware_motion_utils` yet (as above); the arrival checker needs its trajectory functions and the gate does not use it                                                                                                                    |
| `src/stopgap/autoware_command_mode_types/sources.hpp`, unchanged                                                                                                                                           | `autoware_command_mode_types` (`I4`) is ported with `I2` (#5); the copy goes when it lands                                                                                                                                                                   |
| `IsFilterActivated` is a plain struct in `control_command_filter.hpp`                                                                                                                                      | Autoware takes it from `autoware_vehicle_cmd_gate`, the legacy gate `I18`, which the island does not deploy (design V1.0 section 4.3); the gate never publishes it                                                                                           |
| No `Compatibility` stage (`AdapiPauseInterface`, `EmergencyInterface`, `ModerateStopInterface`) and its parameters                                                                                         | `vehicle_cmd_gate`'s HPC-side API services (pause, external emergency, moderate stop); design V1.0 section 8.1 has no such HPC-to-island interface, and every HPC input reaches the island through `N1`. They also need `autoware_component_interface_utils` |
| `config/default.param.yaml` is `config/control_command_gate.param.yaml`, with a schema                                                                                                                     | The repository's parameter convention (CONTRIBUTING.md)                                                                                                                                                                                                      |
| No `launch/` and no `design/`                                                                                                                                                                              | The bringup launches the node and its contract states the interface                                                                                                                                                                                          |

Autoware ships no unit tests for this package at 0.53.2 (its `BUILD_TESTING`
block is empty); pre-commit runs `clang-format` and `cpplint` on it here.
Arbitration, the reserved sources, the filter limits and the built-in stop
are checked in the host image `host_test_control_command_gate`
(`autoware_safety_island_test_harness`).
