# mrm_emergency_stop_operator

## Purpose

MRM emergency stop operator is a node that generates emergency stop commands according to the emergency stop MRM order.

## Inner-workings / Algorithms

## Inputs / Outputs

### Input

| Name                                 | Type                                  | Description                                                                                                                   |
| ------------------------------------ | ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `~/input/mrm/emergency_stop/operate` | `tier4_system_msgs::srv::OperateMrm`  | MRM execution order                                                                                                           |
| `~/input/control/control_cmd`        | `autoware_control_msgs::msg::Control` | Control command output from the last node of the control component. Used for the initial value of the emergency stop command. |
|                                      |                                       |                                                                                                                               |

### Output

| Name                                      | Type                                        | Description            |
| ----------------------------------------- | ------------------------------------------- | ---------------------- |
| `~/output/mrm/emergency_stop/status`      | `tier4_system_msgs::msg::MrmBehaviorStatus` | MRM execution status   |
| `~/output/mrm/emergency_stop/control_cmd` | `autoware_control_msgs::msg::Control`       | Emergency stop command |

## Parameters

{{ json_to_markdown("system/mrm_emergency_stop_operator/schema/mrm_emergency_stop_operator.schema.json") }}

## Assumptions / Known limits

TBD.

## On the safety island

This is Autoware's `mrm_emergency_stop_operator` from autoware_universe
0.53.2 (Autoware 2.1.0), node `I6` of the safety island, partition P0
(design V1.0 sections 4.1 and 9.1): the braking path of B4. It runs on
nano-ros's rclcpp-compatible C++ API. The bringup's
`launch/nodes/mrm_emergency_stop_operator.launch.xml` launches it, and
`launch/nodes/mrm_emergency_stop_operator.contract.yaml` states its
endpoints and rates.

| Name                                 | Type                                        | Edge | Description                                                       |
| :----------------------------------- | :------------------------------------------ | :--- | :---------------------------------------------------------------- |
| `/system/mrm/emergency_stop/operate` | `tier4_system_msgs::srv::OperateMrm`        | D12  | From `I7` mrm_handler                                             |
| `/si/command/control_cmd`            | `autoware_control_msgs::msg::Control`       |      | The command `I1` last sent to the vehicle, the stop's start point |
| `/system/mrm/emergency_stop/status`  | `tier4_system_msgs::msg::MrmBehaviorStatus` | D12  | To `I7`                                                           |
| `/system/emergency/control_cmd`      | `autoware_control_msgs::msg::Control`       | E8   | The emergency-stop command to `I1`, 100 Hz                        |

### Deviations from Autoware

| Change                                                                                                                                      | Why                                                                                                                                              |
| :------------------------------------------------------------------------------------------------------------------------------------------ | :----------------------------------------------------------------------------------------------------------------------------------------------- |
| `autoware::agnocast_wrapper` replaced by `rclcpp`                                                                                           | nano-ros has no agnocast; the wrapper without agnocast is plain `rclcpp`                                                                         |
| The constructor takes `rclcpp::NodeHandle`; `RCLCPP_COMPONENTS_REGISTER_NODE` is dropped                                                    | nano-ros's image entry constructs a component as `Class(rclcpp::NodeHandle)` (nano-ros gap)                                                      |
| `ALLOCATE_OUTPUT_MESSAGE_UNIQUE` is `std::make_unique`                                                                                      | Its meaning without agnocast                                                                                                                     |
| The two publishers are `mutable`                                                                                                            | nano-ros's `Publisher<M>::SharedPtr` passes its constness to the publisher, and Autoware publishes from `const` member functions (nano-ros gap)  |
| No `add_on_set_parameters_callback` (and no `autoware_utils`, `rcl_interfaces`)                                                             | A dependency on `rcl_interfaces` breaks the workspace's nano-ros build (nano-ros gap); the island's parameters are fixed in the image anyway     |
| No driving-mode interface (`DrivingModeRequest`, `DrivingModeInfo`, `DrivingModeFlag`, `DrivingModeMrmState`)                               | The island selects its command source through `I2`/`I3` and `I1`, not Autoware's driving-mode manager, and those types carry unbounded sequences |
| `CMakeLists.txt`: `ament_cmake_auto` and `nros_components_register_node` with the literal target name; `src/` is a public include directory | nano-ros builds ament packages; its metadata probe takes the target literally and includes the header named in the registration                  |
| No `launch/` and no `design/`                                                                                                               | The bringup launches the node and its contract states the interface                                                                              |

Autoware ships no unit tests for this package at 0.53.2; pre-commit runs
`clang-format` and `cpplint` on it here. The deceleration profile and the
steering are checked in a host image, with the island's changes.
