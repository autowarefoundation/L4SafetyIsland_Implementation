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

### B4: braking without steering

B4 brakes and declines to steer (design V1.0 section 3.1). The operator
starts from the command the vehicle last received, ramps the acceleration at
`target_jerk` down to `target_acceleration` (`a_emg`) and holds it, as
Autoware does. The steering tire angle is held and relaxes toward straight
at `steering_relaxation_rate`, never past straight, so the command never
moves away from the angle it started at; `steering_tire_rotation_rate`
carries that rate. Autoware holds the angle unchanged.

### Parameters

`config/mrm_emergency_stop_operator.param.yaml` holds the island's values:

| Parameter                  | Autoware | Island     | Why                                                                                  |
| :------------------------- | :------- | :--------- | :----------------------------------------------------------------------------------- |
| `update_rate`              | 30 Hz    | 100 Hz     | E8 is a 100 Hz command, the P0 cycle (design V1.0 section 9.1)                       |
| `target_acceleration`      | -2.5     | -2.5 m/s^2 | `a_emg`. PROVISIONAL: Autoware's value until design V1.0 open decision 15(b) sets it |
| `target_jerk`              | -1.5     | -1.5 m/s^3 | Autoware's value                                                                     |
| `steering_relaxation_rate` | (none)   | 0.1 rad/s  | New for B4. PROVISIONAL: design V1.0 open decision 15(c)                             |

### Not in the deployment images yet

The host test images run this node; `system.launch.xml` does not include it.
The pinned nano-ros (nightly-2026-12-12) takes the entity census of a cross
image without the launch remaps (nano-ros #6507) and for at most four nodes
(nano-ros #6518), so `host_freertos` and `s32z2` refuse it. nightly-2026-12-15
has both fixes but refuses the remapped `OperateMrm` service names as topics.

### Deviations from Autoware

| Change                                                                                                                                      | Why                                                                                                                                              |
| :------------------------------------------------------------------------------------------------------------------------------------------ | :----------------------------------------------------------------------------------------------------------------------------------------------- |
| `autoware::agnocast_wrapper` replaced by `rclcpp`                                                                                           | nano-ros has no agnocast; the wrapper without agnocast is plain `rclcpp`                                                                         |
| The constructor takes `rclcpp::NodeHandle`; `RCLCPP_COMPONENTS_REGISTER_NODE` is dropped                                                    | nano-ros's image entry constructs a component as `Class(rclcpp::NodeHandle)` (nano-ros gap)                                                      |
| `ALLOCATE_OUTPUT_MESSAGE_UNIQUE` is `std::make_unique`                                                                                      | Its meaning without agnocast                                                                                                                     |
| The two publishers are `mutable`                                                                                                            | nano-ros's `Publisher<M>::SharedPtr` passes its constness to the publisher, and Autoware publishes from `const` member functions (nano-ros gap)  |
| No `add_on_set_parameters_callback` (and no `autoware_utils`, `rcl_interfaces`)                                                             | A dependency on `rcl_interfaces` breaks the workspace's nano-ros build (nano-ros gap); the island's parameters are fixed in the image anyway     |
| No driving-mode interface (`DrivingModeRequest`, `DrivingModeInfo`, `DrivingModeFlag`, `DrivingModeMrmState`)                               | The island selects its command source through `I2`/`I3` and `I1`, not Autoware's driving-mode manager, and those types carry unbounded sequences |
| The steering relaxation (`relaxSteering`, `steering_relaxation_rate`)                                                                       | B4, above                                                                                                                                        |
| The first braking command is published in the OperateMrm callback                                                                           | The decision budget gives `I6` 4 ms (`safety_floor.contract.yaml`); the next tick may be 10 ms away (the `on_operate` path of the contract)      |
| `CMakeLists.txt`: `ament_cmake_auto` and `nros_components_register_node` with the literal target name; `src/` is a public include directory | nano-ros builds ament packages; its metadata probe takes the target literally and includes the header named in the registration                  |
| No `launch/` and no `design/`                                                                                                               | The bringup launches the node and its contract states the interface                                                                              |
| A trace marker after the control command publish (`rclcpp::trace_marker`, marker 1)                                                         | Actuator-command egress in the island's trace ([integration.md](../../docs/testing/integration.md#island-trace))                                 |

Autoware ships no unit tests for this package at 0.53.2; pre-commit runs
`clang-format` and `cpplint` on it here. The deceleration profile and the
steering are checked in the host image `host_test_mrm_service_path`
(`autoware_safety_island_test_harness`).
