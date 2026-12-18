# autoware_command_mode_decider

## Overview

This package determines the priorities of vehicle behavior.
The determined behavior is published to the switcher node as command mode.
The command mode is the unified concept of operation mode and MRM.
Typically, the system will select a specified operation mode when normal, and if it is not available, select an appropriate MRM.
Since the command mode selection algorithm is system-dependent, developers can implement any logic they want through plugins.

![peripheral-ros-graph](./doc/peripheral-ros-graph.drawio.svg)

## Debug topic

The debug topic type is Int32MultiArrayStamped. Each item represents the following.
Here, manual mode means the state where the autoware control is false.
Note that operation mode and command mode can be divided into narrow and broad senses depending on whether it contains manual mode.

| Index | Description                                                       | Mode candidates                     |
| ----- | ----------------------------------------------------------------- | ----------------------------------- |
| 0     | This is the current command mode.                                 | operation mode, manual control, MRM |
| 1     | This is the current operation mode.                               | operation mode                      |
| 2     | This is the last operation mode where the transition is complete. | operation mode, manual control      |
| 3     | This is the requested autoware control.                           | boolean value (0 or 1)              |
| 4     | This is the requested operation mode.                             | operation mode                      |
| 5+    | These are the decided command modes.                              | operation mode, MRM                 |

## On the safety island

This is Autoware's `command_mode_decider` from autoware_universe 0.53.2
(Autoware 2.1.0), node `I2` of the safety island, partition P0 (design V1.0
sections 4.1, 9.1 and 10.4), with the decider of
`autoware_command_mode_decider_plugins` linked in. It runs on nano-ros's
rclcpp-compatible C++ API. The bringup's
`launch/nodes/command_mode_decider.launch.xml` launches it, and
`launch/nodes/command_mode_decider.contract.yaml` states its endpoints and
rates.

| Name                                             | Type                                               | Edge | Description                                                       |
| :----------------------------------------------- | :------------------------------------------------- | :--- | :---------------------------------------------------------------- |
| `/si/internal/island_mode`                       | `autoware_safety_island_msgs::msg::IslandMode`     | D15  | From `N3` si_state_machine; added on the island                   |
| `/si/internal/fault_verdict`                     | `autoware_safety_island_msgs::msg::FaultVerdict`   | D14  | From `N8` si_fault_manager; added on the island                   |
| `/si/internal/command_mode`                      | `tier4_system_msgs::msg::CommandModeRequest`       | D20  | The decided command mode to `I3` command_mode_switcher            |
| `/si/internal/command_mode_status`               | `tier4_system_msgs::msg::CommandModeStatus`        |      | From `I3`                                                         |
| `/system/operation_mode/change_operation_mode`   | `autoware_system_msgs::srv::ChangeOperationMode`   |      | The HPC's operation-mode request (AD API); no island node yet     |
| `/system/operation_mode/change_autoware_control` | `autoware_system_msgs::srv::ChangeAutowareControl` |      | As above                                                          |
| `/system/command_mode/transition/available`      | `tier4_system_msgs::msg::ModeChangeAvailable`      |      | The HPC's transition availability; no island node yet             |
| `/vehicle/status/control_mode`                   | `autoware_vehicle_msgs::msg::ControlModeReport`    |      | From the vehicle interface                                        |
| `/system/operation_mode/state`                   | `autoware_adapi_v1_msgs::msg::OperationModeState`  |      | As in Autoware                                                    |
| `/si/internal/command_mode_mrm_state`            | `autoware_adapi_v1_msgs::msg::MrmState`            |      | The decider's own; `I7` publishes the island's MrmState (badge H) |

`I8`'s validation reject (D19) comes with WP7.

### Decision table

The decider plugin is replaced by one decider linked into the node: no
plugin is loaded at runtime (design V1.0 section 4.1). Its rank order is
Autoware's: the requested operation mode if it is available, then pull
over, comfortable stop and emergency stop, else no mode, which leaves the
control command gate's built-in stop. That is the order of design V1.0
section 10.4: nominal or external (the requested operation mode), fallback,
emergency stop, built-in stop.

What is available is decided by a static table,
`include/autoware_command_mode_decider/island_availability.hpp`, from `N3`'s
island mode and `N8`'s fault severity. It takes the place of the command
mode availability that Autoware's diagnostic graph publishes on the HPC.
Each row admits:

| Island mode                                                                      | `NONE`, `DEGRADE`                | `HPC_LOST`           | `BLACKOUT`           |
| :------------------------------------------------------------------------------- | :------------------------------- | :------------------- | :------------------- |
| `BOOT`, `SELF_TEST`, `STANDBY`                                                   | stop, emergency stop             | stop, emergency stop | emergency stop       |
| `ADS_ACTIVE`, `DEGRADED`                                                         | autonomous, stop, emergency stop | emergency stop       | emergency stop       |
| `LANE_KEEP_HOLD`, `MRM_PREPARE`, `MRM_EXECUTE`, `MRM_COMPLETE`, `EMERGENCY_STOP` | emergency stop                   | emergency stop       | emergency stop       |
| `SAFE_STOP`                                                                      | stop, emergency stop             | stop, emergency stop | stop, emergency stop |

- The emergency stop is admitted in every row: B4 has no precondition
  (design V1.0 section 3.2), and a blackout admits nothing else outside
  `SAFE_STOP`.
- In `SAFE_STOP` the vehicle is at standstill and `I5` secures it in every
  severity, `BLACKOUT` included: B4 ends there (design V1.0 sections 3.1
  and 3.2). With the stop mode requested, the rank order selects it.
  `MRM_COMPLETE` and `EMERGENCY_STOP` keep the emergency stop only: the
  vehicle is not secured yet.
- A worse verdict never admits a mode a better one does not. The header
  checks all three properties when it is compiled.
- The fallback modes (pull over, comfortable stop) and the external ones
  (local, remote) have no island source yet and are admitted nowhere; B2
  and B3 decide the emergency stop until their sources exist.
- The availability is stamped with the older of the two inputs, so
  Autoware's 1 s availability timeout leaves no mode, the gate's built-in
  stop, once either input is silent.
- Either input decides at once; the 100 Hz tick decides on the timeouts.

### Parameters

| Parameter     | Autoware | Island | Why                                    |
| :------------ | :------- | :----- | :------------------------------------- |
| `update_rate` | 10 Hz    | 100 Hz | The P0 cycle (design V1.0 section 9.1) |

The island keeps Autoware's initial request, the stop mode: the HPC
requests the autonomous mode through the AD API, and the island admits it
only in `ADS_ACTIVE` and `DEGRADED`.

### Not in the deployment images yet

The host test image `host_test_command_mode_decider` runs this node;
`system.launch.xml` does not include it. The pinned nano-ros
(nightly-2026-12-12) takes the entity census of a cross image for at most
four nodes (nano-ros #6518).

### Deviations from Autoware

The bringup launches the node, so `launch/` is not kept. Autoware ships no
unit tests for this package at 0.53.2; pre-commit runs `clang-format` and
`cpplint` on it here, and `host_test_command_mode_decider`
(`autoware_safety_island_test_harness`) checks every row of the table with
both requests, the rank order, and the inputs going silent.

| Change                                                                                                                                                                                                                           | Why                                                                                                                                                                     |
| :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pluginlib` dropped; `CommandModeDecider` moved from `autoware_command_mode_decider_plugins` and constructed directly                                                                                                            | No plugin is loaded at runtime (design V1.0 section 4.1); `plugin_name` must name the linked decider                                                                    |
| `~/command_mode/availability` replaced by `~/island/mode` and `~/island/fault_verdict` through the static table                                                                                                                  | The island decides from `N3` and `N8` (D14, D15), not from the HPC's diagnostic graph                                                                                   |
| No `~/debug` publisher                                                                                                                                                                                                           | Its type, `autoware_internal_debug_msgs/Int32MultiArrayStamped`, is not in the workspace                                                                                |
| `CMakeLists.txt`: `ament_cmake_auto` and `nros_components_register_node` with the literal target and the header; `src/` is a public include directory; the executable is `command_mode_decider`, not `command_mode_decider_node` | nano-ros builds ament packages; its metadata probe finds a node only through that call and joins it to the launch node by the executable's name (nano-ros #6930, #6931) |
| `config/default.param.yaml` is `config/command_mode_decider.param.yaml`, with a schema                                                                                                                                           | The repository checks each parameter file against the schema of the same name                                                                                           |
| `update_rate` 100                                                                                                                                                                                                                | Parameters, above                                                                                                                                                       |
