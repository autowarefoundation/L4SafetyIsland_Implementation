# Trajectory Follower Nodes

## Purpose

Generate control commands to follow a given Trajectory.

## Design

This is a node of the functionalities implemented in the controller class derived from [autoware_trajectory_follower_base](../autoware_trajectory_follower_base/README.md#trajectory-follower) package. It has instances of those functionalities, gives them input data to perform calculations, and publishes control commands.

By default, the controller instance with the `Controller` class as follows is used.

```plantuml
@startuml
package autoware_trajectory_follower_base {
abstract class LateralControllerInterface {

    virtual run(InputData, stamp)

}
abstract class LongitudinalControllerInterface {

    virtual run(InputData, stamp, LateralSyncData)

}

struct InputData {
trajectory
odometry
steering
accel
steering_offset
}
struct LateralSyncData {
is_steer_converged
}
}

package autoware_mpc_lateral_controller {
class MPCLateralController {
run(InputData, stamp) override
}
}
package pure_pursuit {
class PurePursuitLateralController {
run(InputData, stamp) override
}
}
package pid_longitudinal_controller {
class PIDLongitudinalController {
run(InputData, stamp, LateralSyncData) override
}
}

package autoware_trajectory_follower_node {
class Controller {
longitudinal_controller_
lateral_controller_
onTimer()
createInputData(): InputData
}
}

MPCLateralController --|> LateralControllerInterface
PurePursuitLateralController --|> LateralControllerInterface
PIDLongitudinalController --|> LongitudinalControllerInterface

LateralSyncData ..> LongitudinalControllerInterface
InputData ..> LateralControllerInterface
InputData ..> LongitudinalControllerInterface

LateralControllerInterface --o Controller
LongitudinalControllerInterface --o Controller
InputData ..> Controller
@enduml
```

The process flow of `Controller` class is as follows.

```cpp
// 1. create input data
const auto input_data = createInputData(*get_clock());
if (!input_data) {
  return;
}

// 2. run the lateral controller
const auto lat_result = lateral_controller_->run(*input_data, stamp);
if (!lat_result) {
  return;
}

// 3. run the longitudinal controller
const auto lon_result =
  longitudinal_controller_->run(*input_data, stamp, previous_lateral_sync_data_);

// 4. keep the lateral result for the longitudinal controller of the next cycle
previous_lateral_sync_data_ = lat_result->sync_data;
if (!lon_result) {
  return;
}

// 5. publish control command
control_cmd_pub_->publish(out);
```

Giving the longitudinal controller information about steer convergence allows it to control steer when stopped if following parameters are `true`

- lateral controller
  - `keep_steer_control_until_converged`
- longitudinal controller
  - `enable_keep_stopped_until_steer_convergence`

### Inputs / Outputs / API

#### Inputs

- `autoware_planning_msgs/Trajectory` : reference trajectory to follow.
- `nav_msgs/Odometry`: current odometry
- `autoware_vehicle_msgs/SteeringReport` current steering

#### Outputs

- `autoware_control_msgs/Control`: message containing both lateral and longitudinal commands.
- `autoware_control_msgs/ControlHorizon`: message containing both lateral and longitudinal horizon commands. this is NOT published by default. by using this, the performance of vehicle control may be improved, and by turning the default on, it can be used as an experimental topic.

#### Parameter

- `trajectory_reference_mode`: `spatial` or `temporal` (default: `spatial`)
  - `spatial`: the reference trajectory is tracked based on distance, calculating the time step of
    each prediction point from distance and velocity.
  - `temporal`: the reference trajectory's `time_from_start` field is used directly to track the
    trajectory based on time steps.
  - This parameter is declared here and shared with the lateral (MPC) and longitudinal (PID)
    controllers.
- `ctrl_period`: control commands publishing period
- `timeout_thr_sec`: duration in second after which input messages are discarded.
  - Each time the node receives lateral and longitudinal commands from each controller, it publishes an `Control` if the following two conditions are met.
    1. Both commands have been received.
    2. The last received commands are not older than defined by `timeout_thr_sec`.
- `cyclic_message_timeout_thr_sec`: duration in second for monitoring incoming trajectory messages via diagnostic updater (default: 0.9)
  - The diagnostic updater will report ERROR status if:
    1. No trajectory message has been received yet.
    2. The elapsed time since the last trajectory message exceeds this threshold.
  - This parameter helps monitor the health of the trajectory input stream.
- `lateral_controller_mode`: `mpc` or `pure_pursuit`
  - (currently there is only `PID` for longitudinal controller)
- `enable_control_cmd_horizon_pub`: publish `ControlHorizon` or not (default: false)

## Debugging

Debug information are published by the lateral and longitudinal controller using `autoware_internal_debug_msgs/Float32MultiArrayStamped` messages.

A configuration file for [PlotJuggler](https://github.com/facontidavide/PlotJuggler) is provided in the `config` folder which, when loaded, allow to automatically subscribe and visualize information useful for debugging.

In addition, the predicted MPC trajectory is published on topic `output/lateral/predicted_trajectory` and can be visualized in Rviz.

## On the safety island

This is Autoware's trajectory follower from autoware_universe 0.53.2
(Autoware 2.1.0): nodes `I9` (`autoware_trajectory_follower_node`), `I10`
(`autoware_mpc_lateral_controller`), `I11`
(`autoware_pid_longitudinal_controller`) and `I12`
(`autoware_trajectory_follower_base`) of the safety island, partition P3, the
QM nominal tier of the two-tier controller (design V1.0 sections 4.1, 4.2 and
9.1). Its command is `I1`'s main source (E1). The bringup's
`launch/nodes/trajectory_follower.launch.xml` launches it with MPC lateral and
PID longitudinal control, and `launch/nodes/trajectory_follower.contract.yaml`
states its endpoints and rates.

The Autoware libraries it links come unchanged from the same release unless
their README lists a change: `autoware_interpolation`, `autoware_motion_utils`,
`autoware_osqp_interface` and `autoware_vehicle_info_utils` from
autoware_core 1.10.0, and `autoware_utils` with its `_debug`, `_geometry`,
`_logging`, `_math`, `_rclcpp`, `_system` and `_visualization` packages from
autoware_utils 1.11.0. Eigen, OSQP, fmt, tl::expected and the Boost headers
are vendored in `third_party/`.

| Name                                       | Type                                              | Edge | Description                                     |
| :----------------------------------------- | :------------------------------------------------ | :--- | :---------------------------------------------- |
| `/si/verified/trajectory`                  | `autoware_planning_msgs::msg::Trajectory`         | B1   | The HPC's trajectory, through `N1`              |
| `/si/verified/operation_mode_state`        | `autoware_adapi_v1_msgs::msg::OperationModeState` | B2   | The HPC's operation mode, through `N1`          |
| `/si/ego/kinematic_state`                  | `nav_msgs::msg::Odometry`                         | E    | The island's ego state, from `N4`               |
| `/si/ego/acceleration`                     | `geometry_msgs::msg::AccelWithCovarianceStamped`  | E    | The island's acceleration, from `N4`            |
| `/vehicle/status/steering_status`          | `autoware_vehicle_msgs::msg::SteeringReport`      | V    | From `I16`                                      |
| `/control/trajectory_follower/control_cmd` | `autoware_control_msgs::msg::Control`             | E1   | The nominal command to `I1`, every 0.03 s       |
| `/si/internal/fault_event`                 | `autoware_safety_island_msgs::msg::FaultEvent`    | none | `NOMINAL_CONTROLLER_FAILED` to `N8`, source 109 |

Every controller input is a polling subscription with `KEEP_LAST` depth 1, as
Autoware's `InterProcessPollingSubscriber` creates it (design V1.0 section
9.3).

### Does not build yet: nano-ros gaps

The port stops at gaps in nano-ros's rclcpp-compatible API and build surface.
They are reported to nano-ros and not worked around here; the images
`host_test_trajectory_follower` and `qemu_r52_test_trajectory_follower` fail
until they are fixed (nano-ros tracking issue NEWSLabNTU/nano-ros#7068). TODO: drop each row
when the pinned nano-ros fixes it.

| Gap                                                                                                                                                                                                                                                                                                    | Where it stops the build                                                                                                | nano-ros                                               |
| :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------- | :----------------------------------------------------- |
| No `tf2`, `tf2_geometry_msgs`, `tf2_eigen` (nor the `tf2_ros` and KDL headers `tf2_geometry_msgs.hpp` includes) (`tf2_eigen` waits for an Eigen in nano-ros, NEWSLabNTU/nano-ros#7074)                                                                                                                 | `autoware_utils_geometry`, `autoware_interpolation`, `autoware_motion_utils`, MPC, PID                                  | NEWSLabNTU/nano-ros#7067, NEWSLabNTU/nano-ros#7070     |
| `autoware_utils_rclcpp`'s polling subscriber and `SyncParametersClient`; fixed on nano-ros main (PR NEWSLabNTU/nano-ros#6980), not in nightly-2026-12-18                                                                                                                                               | The node's five inputs; `autoware_vehicle_info_utils`                                                                   | NEWSLabNTU/nano-ros#6969 (PR NEWSLabNTU/nano-ros#6980) |
| `target_link_libraries(<t> <libs>)` (plain signature) after `ament_auto_add_library`, which uses the keyword signature                                                                                                                                                                                 | `autoware_osqp_interface`, `autoware_utils_debug` (configure)                                                           | NEWSLabNTU/nano-ros#7084                               |
| No `autoware_ament_auto_package()` in `autoware_cmake`                                                                                                                                                                                                                                                 | `autoware_osqp_interface`, `autoware_interpolation`, `autoware_motion_utils`, `autoware_vehicle_info_utils` (configure) | NEWSLabNTU/nano-ros#7084                               |
| `ament_auto_add_library(<t> SHARED DIRECTORY src)` takes `DIRECTORY` for a source file                                                                                                                                                                                                                 | `autoware_motion_utils`, `autoware_pid_longitudinal_controller` (configure)                                             | NEWSLabNTU/nano-ros#7084                               |
| The source-metadata sync does not see a component registered with `autoware_agnocast_wrapper_register_node`, and does not expand `${VAR}` in `EXECUTABLE`                                                                                                                                              | The image's entity inventory (configure)                                                                                | NEWSLabNTU/nano-ros#7084                               |
| Message C++ API: no `emplace_back`, `reserve`, `value_type` on sequences; fixed-size arrays are C arrays, not `std::array`; no `rosidl` builders (`geometry_msgs::build<>()`); no `msg/detail/*__struct.hpp` headers; no conversion between `builtin_interfaces::msg::Duration` and `rclcpp::Duration` | Every package that reads trajectories or markers                                                                        | NEWSLabNTU/nano-ros#7081                               |
| `visualization_msgs::msg::Marker::type` is generated as `type_`                                                                                                                                                                                                                                        | `autoware_utils_visualization`                                                                                          | NEWSLabNTU/nano-ros#7082                               |
| No `OnSetParametersCallbackHandle` and `rcl_interfaces::msg::SetParametersResult` (the MPC's parameter callback)                                                                                                                                                                                       | `autoware_mpc_lateral_controller`                                                                                       | NEWSLabNTU/nano-ros#7083                               |
| No `rcutils` headers (`rcutils/logging.h`, `rcutils/allocator.h`), used by the MPC's log writer and `LoggerLevelConfigure`                                                                                                                                                                             | `autoware_mpc_lateral_controller`, `autoware_utils_logging`                                                             | NEWSLabNTU/nano-ros#7080                               |
| No `Publisher::get_gid()` (`PublishedTimePublisher`); `rclcpp::Owned<Publisher>` is not copyable (`TimeKeeper`)                                                                                                                                                                                        | The node; `autoware_utils_debug`                                                                                        | NEWSLabNTU/nano-ros#7083                               |
| The Cortex-R52 toolchain forces `-std=c++17`, where newlib hides `M_PI`; CMake's default is `gnu++17`                                                                                                                                                                                                  | `autoware_mpc_lateral_controller` on `qemu_r52`                                                                         | NEWSLabNTU/nano-ros#7085                               |
| No message bound table for `logging_demo` (`LoggerLevelConfigure`'s service)                                                                                                                                                                                                                           | Sizing (warning)                                                                                                        | NEWSLabNTU/nano-ros#7086                               |

### Changes from upstream

| Change                                                                                                                                                                                                                                                   | Why                                                                                                                                                        |
| :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `package.xml`: no `autoware_pure_pursuit`; `src/controller_node.cpp`: no pure pursuit lateral controller                                                                                                                                                 | RTOS: a static configuration, MPC lateral only (`I10`); pure pursuit is not ported to the island                                                           |
| `include/.../visibility_control.hpp` (here, `autoware_trajectory_follower_base`, `autoware_osqp_interface`): `__ARM_EABI__` takes the GCC branch                                                                                                         | RTOS: the Cortex-R52 build is neither Linux nor macOS and stopped at `#error "Unsupported Build Configuration"`                                            |
| `param/lateral/mpc.param.yaml`: `osqp_max_iter: 500`, `osqp_time_limit: 0.01`                                                                                                                                                                            | `I10`'s solve bounds (design V1.0 section 4.2, issue #2); see [autoware_mpc_lateral_controller](../autoware_mpc_lateral_controller/README.md#solve-bounds) |
| `autoware_interpolation`'s `validateKeysAndValues`, both `zero_order_hold`, the `SplineInterpolationPoints2d` constructor and `splineYawFromPoints`: an overload for a message sequence (`rclcpp::if_sequence`) beside each upstream template, same body | RTOS: a bounded message sequence is not a `std::vector`, so `const std::vector<T> &` cannot deduce `T` from it (NEWSLabNTU/nano-ros#8266)                  |
| `src/controller_node.cpp`, `package.xml`: publisher `~/island/fault_event` (`autoware_safety_island_msgs/FaultEvent`); `LateralOutput::is_solve_bound_reached` (`autoware_trajectory_follower_base`)                                                     | A failed nominal solve is a fault event to `N8` (design V1.0 section 4.2, issue #157)                                                                      |

`I10` bounds every OSQP solve with an iteration cap and a time budget
([autoware_mpc_lateral_controller](../autoware_mpc_lateral_controller/README.md#solve-bounds)).
On the first control tick whose solve stops at either bound, `I9` publishes a
`FaultEvent` to `N8`: code `NOMINAL_CONTROLLER_FAILED`, source 109, severity
`DEGRADE`; it publishes again only after a tick whose solve did not stop at a
bound. `N8` degrades for the drive cycle, for `I2` to select the fallback
tier, which has no mode until `I13` (#10). Autoware's own reaction stays: the
lateral command of a failed solve is the stop command.
The follower's place in the deployment images (partition P3) comes once it
builds.
