# autoware_command_mode_switcher

## Overview

This package activates the target command mode from the decider node.
The activation process for each command mode is implementation dependent, so extensions using plugins are supported.
By implementing the required interface, each plugin will be able to operate under the appropriate state transitions.

## Status

The switcher node will output the following status depending on the plugin status.

| Status                   | Description                                            |
| ------------------------ | ------------------------------------------------------ |
| request                  | This command mode is requested                         |
| transition               | This command mode transition is in progress            |
| vehicle_gate_selected    | The vehicle interface is using this command mode       |
| network_gate_selected    | The ECU is selected (if there are multiple ECUs)       |
| command_gate_selected    | The command source of this command mode is selected    |
| command_source_exclusive | This is the only command mode using the command source |
| command_source_enabled   | This command mode is enabled                           |
| command_source_disabled  | This command mode is disabled                          |

## On the safety island

This is Autoware's `command_mode_switcher` from autoware_universe 0.53.2
(Autoware 2.1.0), node `I3` of the safety island, partition P0 (design V1.0
sections 4.1, 4.3, 9.1 and 10.4), with the switchers of
`autoware_command_mode_switcher_plugins` linked in. It runs on nano-ros's
rclcpp-compatible C++ API. The bringup's
`launch/nodes/command_mode_switcher.launch.xml` launches it, and
`launch/nodes/command_mode_switcher.contract.yaml` states its endpoints and
rates.

| Name                                        | Type                                             | Edge | Description                                                           |
| :------------------------------------------ | :----------------------------------------------- | :--- | :-------------------------------------------------------------------- |
| `/si/internal/command_mode`                 | `tier4_system_msgs::msg::CommandModeRequest`     | D20  | The decided mode from `I2` command_mode_decider                       |
| `/si/internal/command_mode_status`          | `tier4_system_msgs::msg::CommandModeStatus`      |      | The status of every mode, back to `I2`                                |
| `/si/internal/command_source/select`        | `tier4_system_msgs::srv::SelectCommandSource`    | D21  | Selects the mode's source on `I1` control_command_gate                |
| `/si/internal/command_source/status`        | `tier4_system_msgs::msg::CommandSourceStatus`    | D21  | `I1`'s selected source                                                |
| `/si/internal/command_filter/status`        | `tier4_system_msgs::msg::CommandFilterStatus`    | D21  | Whether `I1`'s transition filter is on                                |
| `/vehicle/status/control_mode`              | `autoware_vehicle_msgs::msg::ControlModeReport`  |      | From the vehicle interface                                            |
| `/control/control_mode_request`             | `autoware_vehicle_msgs::srv::ControlModeCommand` |      | The vehicle's control-mode request; no island server yet              |
| `/system/command_mode/transition/completed` | `tier4_system_msgs::msg::ModeChangeAvailable`    |      | The HPC's flag that the autonomous mode took over; no island node yet |
| `/system/election/status`                   | `tier4_external_api_msgs::msg::ElectionStatus`   |      | Autoware's ECU election; the island is one ECU, nothing publishes it  |

### Static configuration

The switcher plugins are replaced by the switchers linked into the node: no
plugin is loaded at runtime (design V1.0 section 4.1). Each mode has one
source on the gate:

| Mode             | Switcher                | Source                | Note                                                                                           |
| :--------------- | :---------------------- | :-------------------- | :--------------------------------------------------------------------------------------------- |
| `stop`           | `StopSwitcher`          | `stop` (11)           | `I5` stop_mode_operator                                                                        |
| `autonomous`     | `AutonomousSwitcher`    | `main` (12)           | `I9`; its transition is over when the HPC says so                                              |
| `local`          | `LocalSwitcher`         | `local` (13)          | Reserved on the gate (`N23`)                                                                   |
| `remote`         | `RemoteSwitcher`        | `remote` (14)         | Reserved on the gate                                                                           |
| `emergency_stop` | `EmergencyStopSwitcher` | `emergency_stop` (21) | `I6` mrm_emergency_stop_operator, `I7` mrm_handler                                             |
| `pull_over`      | `PullOverSwitcher`      | `fallback` (22)       | Autoware: `main`. The island's fallback tier (`I13`, `N7`, section 10.4); reserved on the gate |

The comfortable stop is not linked: Autoware's switcher asks the HPC's
planner for it through a velocity limit (`autoware_internal_planning_msgs`,
not in this workspace), and on the island the fallback tier takes its place.
`I2` decides no fallback mode yet; a request for one finds no switcher, and
Autoware's switcher keeps its current mode, as it does for any mode it does
not know.

The list of switchers is in the node's code, not in a `plugins` parameter:
nano-ros cannot declare a string-array parameter yet (the gap is marked in
`src/command_mode_switcher.cpp`).

### Transitions

As in Autoware: on a new decided mode the switcher selects the mode's source
on the gate, with the gate's transition filter on while the vehicle is (or
is about to be) under autoware control; once the mode's transition is over
it selects the source again with the filter off. It sends one selection at a
time and waits for the gate's answer, so a mode decided meanwhile waits for
it. `host_test_command_mode_switcher` (`autoware_safety_island_test_harness`)
checks every transition between the six modes, the selections each makes,
the time it takes in P0 cycles, and that no selection is sent while one is
unanswered or while a transition is incomplete.

### Parameters

| Parameter     | Autoware | Island | Why                                    |
| :------------ | :------- | :----- | :------------------------------------- |
| `update_rate` | 10 Hz    | 100 Hz | The P0 cycle (design V1.0 section 9.1) |
| `plugins`     | 7 names  | none   | Static configuration, above            |

### Not in the deployment images yet

The host test image `host_test_command_mode_switcher` runs this node;
`system.launch.xml` does not include it. The pinned nano-ros
(nightly-2026-12-12) takes the entity census of a cross image for at most
four nodes (nano-ros #6518).

### Deviations from Autoware

The bringup launches the node, so `launch/` is not kept. Autoware ships no
unit tests for this package at 0.53.2; pre-commit runs `clang-format` and
`cpplint` on it here.

| Change                                                                                                                                                                                                                             | Why                                                                                                                                                                     |
| :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pluginlib` dropped; the switchers moved from `autoware_command_mode_switcher_plugins` to `src/plugins/` and constructed by name from a static table                                                                               | No plugin is loaded at runtime (design V1.0 section 4.1)                                                                                                                |
| `ComfortableStopSwitcher` not linked                                                                                                                                                                                               | Static configuration, above                                                                                                                                             |
| `PullOverSwitcher` selects `fallback` (22), not `main`                                                                                                                                                                             | Static configuration, above                                                                                                                                             |
| The switchers are listed in the code, not in `plugins`                                                                                                                                                                             | nano-ros has no string-array parameter                                                                                                                                  |
| The gate and vehicle clients are `rclcpp::Owned<rclcpp::PollClient<...>>`; the reply is polled in `is_requesting()` instead of a per-request callback                                                                              | nano-ros takes no per-request callback on an image without `std::promise` (the S32Z2 image), and every package is built for every image                                 |
| `service_is_ready()` is read as `ok()` and `value()`                                                                                                                                                                               | nano-ros returns a `ResultOf<bool>` whose `bool` is the probe's success, so Autoware's `!service_is_ready()` would send with no server                                  |
| `CMakeLists.txt`: `ament_cmake_auto` and `nros_components_register_node` with the literal target and the header; `src/` is a public include directory; the executable is `command_mode_switcher`, not `command_mode_switcher_node` | nano-ros builds ament packages; its metadata probe finds a node only through that call and joins it to the launch node by the executable's name (nano-ros #6930, #6931) |
| `config/default.param.yaml` is `config/command_mode_switcher.param.yaml`, with a schema                                                                                                                                            | The repository checks each parameter file against the schema of the same name                                                                                           |
| `update_rate` 100                                                                                                                                                                                                                  | Parameters, above                                                                                                                                                       |
