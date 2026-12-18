# autoware_stop_mode_operator

This package publishes a stop command used when stop mode is selected.

## Auto parking

If `enable_auto_parking` is set to `true`, automatically shifts gear to parking when route is unset/arrived and the vehicle is stopped.
Since the stop mode needs to work independently of localization, velocity should be taken from vehicle status instead of kinematic state.

## On the safety island

This is Autoware's `stop_mode_operator` from autoware_universe 0.53.2
(Autoware 2.1.0), node `I5` of the safety island, partition P0 (design V1.0
sections 4.1 and 9.1): the stop source of `I1` and the auto-park that secures
the vehicle at standstill in B3 and B4. Autoware's C++ sources build on
nano-ros's rclcpp-compatible API with one addition, the trace markers below. The bringup's
`launch/nodes/stop_mode_operator.launch.xml` launches it, and
`launch/nodes/stop_mode_operator.contract.yaml` states its endpoints and
rates.

| Name                                    | Type                                                | Edge | Description                                  |
| :-------------------------------------- | :-------------------------------------------------- | :--- | :------------------------------------------- |
| `/vehicle/status/velocity_status`       | `autoware_vehicle_msgs::msg::VelocityReport`        | V    | From `I16`; the standstill check             |
| `/vehicle/status/steering_status`       | `autoware_vehicle_msgs::msg::SteeringReport`        | V    | From `I16`; the angle the stop command holds |
| `/planning/route_state`                 | `autoware_planning_msgs::msg::RouteState`           |      | See "Route state" below                      |
| `/system/stop_mode/control_cmd`         | `autoware_control_msgs::msg::Control`               | E10  | The stop command to `I1`, 100 Hz             |
| `/system/stop_mode/gear_cmd`            | `autoware_vehicle_msgs::msg::GearCommand`           | E10  | `PARK` at standstill, else `NONE`            |
| `/system/stop_mode/turn_indicators_cmd` | `autoware_vehicle_msgs::msg::TurnIndicatorsCommand` | E10  | `DISABLE`                                    |
| `/system/stop_mode/hazard_lights_cmd`   | `autoware_vehicle_msgs::msg::HazardLightsCommand`   | E10  | `DISABLE`                                    |

No input comes from localization. Gear `PARK` needs velocity reports below
1e-3 m/s for 1 s on end; a report above it, or no report for 1 s, returns the
gear to `NONE`.

### Route state

Autoware parks only when the route state is `UNSET` or `ARRIVED`. Design
V1.0 section 4.1 gives `I5` the vehicle status only, and the island has no
route-state source yet: the contract marks `/planning/route_state` as
published outside the node set, PROVISIONAL. Until a source is chosen, `I5`
on the island never parks.

### Parameters

`config/stop_mode_operator.param.yaml` holds the island's values; Autoware
ships them as `config/default.param.yaml`, without a schema.

| Parameter                | Autoware   | Island     | Why                                                             |
| :----------------------- | :--------- | :--------- | :-------------------------------------------------------------- |
| `rate`                   | 30 Hz      | 100 Hz     | E10 is a 100 Hz command, the P0 cycle (design V1.0 section 9.1) |
| `stop_hold_acceleration` | -1.5 m/s^2 | -1.5 m/s^2 | Autoware's value                                                |
| `enable_auto_parking`    | true       | true       | Gear P at standstill (issue #4)                                 |

### Not in the deployment images yet

The host test image `host_test_stop_mode` runs this node;
`system.launch.xml` does not include it. The pinned nano-ros
(nightly-2026-12-12) takes the entity census of a cross image for at most
four nodes (nano-ros #6518).

### Changes from Autoware

| Change                                                                                                                                | Why                                                                                                              |
| :------------------------------------------------------------------------------------------------------------------------------------ | :--------------------------------------------------------------------------------------------------------------- |
| `CMakeLists.txt`: `ament_cmake_auto` instead of `autoware_cmake`                                                                      | nano-ros provides no `autoware_cmake` (nano-ros gap)                                                             |
| `CMakeLists.txt`: `nros_components_register_node` with a `HEADER`; `src/` a public include directory                                  | The image entry finds no component registered with `rclcpp_components_register_node` (nano-ros gap)              |
| `CMakeLists.txt`: the executable is `stop_mode_operator`, not `stop_mode_operator_node`                                               | nano-ros sizes a component from its contract only when the executable is named after the node (nano-ros gap)     |
| `package.xml`: no `autoware_cmake`, `autoware_motion_utils`, `autoware_vehicle_cmd_gate`, `autoware_lint_common`                      | Not in the island workspace; the sources use none of them, and `autoware_cmake` is the first row                 |
| `config/default.param.yaml` is `config/stop_mode_operator.param.yaml`, with `schema/stop_mode_operator.schema.json`; `rate` is 100 Hz | The island's parameter convention, a schema per parameter file; E10's rate                                       |
| No `launch/` and no `design/`                                                                                                         | The bringup launches the node and its contract states the interface                                              |
| A trace marker after the control and the gear publish (`rclcpp::trace_marker`, markers 1 and 2)                                       | Actuator-command egress in the island's trace ([integration.md](../../docs/testing/integration.md#island-trace)) |

Autoware ships no unit tests for this package at 0.53.2; pre-commit runs
`clang-format` and `cpplint` on it here. The stop command, gear P only at
standstill and the absence of any localization input are checked in the
host image `host_test_stop_mode` (`autoware_safety_island_test_harness`).
