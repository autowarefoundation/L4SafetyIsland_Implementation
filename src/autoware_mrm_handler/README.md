# mrm_handler

## Purpose

MRM Handler is a node to select a proper MRM from a system failure state contained in OperationModeAvailability.

## Inner-workings / Algorithms

### State Transitions

![mrm-state](image/mrm-state.svg)

## Inputs / Outputs

### Input

| Name                                   | Type                                                | Description                                                                                         |
| -------------------------------------- | --------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| `/localization/kinematic_state`        | `nav_msgs::msg::Odometry`                           | Used to decide whether vehicle is stopped or not                                                    |
| `/system/operation_mode/availability`  | `tier4_system_msgs::msg::OperationModeAvailability` | Used to select proper MRM from system available mrm behavior contained in operationModeAvailability |
| `/vehicle/status/control_mode`         | `autoware_vehicle_msgs::msg::ControlModeReport`     | Used to check vehicle mode: autonomous or manual                                                    |
| `/system/mrm/emergency_stop/status`    | `tier4_system_msgs::msg::MrmBehaviorStatus`         | Used to check if MRM emergency stop operation is available                                          |
| `/system/mrm/comfortable_stop/status`  | `tier4_system_msgs::msg::MrmBehaviorStatus`         | Used to check if MRM comfortable stop operation is available                                        |
| `/system/mrm/pull_over_manager/status` | `tier4_system_msgs::msg::MrmBehaviorStatus`         | Used to check if MRM pull over operation is available                                               |
| `/api/operation_mode/state`            | `autoware_adapi_v1_msgs::msg::OperationModeState`   | Used to check whether the current operation mode is AUTO or STOP.                                   |

### Output

| Name                                    | Type                                                | Description                                             |
| --------------------------------------- | --------------------------------------------------- | ------------------------------------------------------- |
| `/system/emergency/gear_cmd`            | `autoware_vehicle_msgs::msg::GearCommand`           | Required to execute proper MRM (send gear cmd)          |
| `/system/emergency/turn_indicators_cmd` | `autoware_vehicle_msgs::msg::TurnIndicatorsCommand` | Required to execute proper MRM (send turn signal cmd)   |
| `/system/emergency/hazard_lights_cmd`   | `autoware_vehicle_msgs::msg::HazardLightsCommand`   | Required to execute proper MRM (send hazard signal cmd) |
| `/system/fail_safe/mrm_state`           | `autoware_adapi_v1_msgs::msg::MrmState`             | Inform MRM execution state and selected MRM behavior    |
| `/system/mrm/emergency_stop/operate`    | `tier4_system_msgs::srv::OperateMrm`                | Execution order for MRM emergency stop                  |
| `/system/mrm/comfortable_stop/operate`  | `tier4_system_msgs::srv::OperateMrm`                | Execution order for MRM comfortable stop                |
| `/system/mrm/pull_over_manager/operate` | `tier4_system_msgs::srv::OperateMrm`                | Execution order for MRM pull over                       |

## Parameters

{{ json_to_markdown("system/autoware_mrm_handler/schema/mrm_handler.schema.json") }}

## Assumptions / Known limits

TBD.

## On the safety island

This is Autoware's `mrm_handler` from autoware_universe 0.53.2 (Autoware
2.1.0), node `I7` of the safety island, partition P0 (design V1.0 sections
4.1 and 9.1). It runs on nano-ros's rclcpp-compatible C++ API. The bringup's
`launch/nodes/mrm_handler.launch.xml` launches it, and
`launch/nodes/mrm_handler.contract.yaml` states its endpoints, rates and
age limits.

### Island inputs

| Name                                  | Type                                                | Edge | Description                                                       |
| :------------------------------------ | :-------------------------------------------------- | :--- | :---------------------------------------------------------------- |
| `/system/operation_mode/availability` | `tier4_system_msgs::msg::OperationModeAvailability` | D1   | From `N2` si_hpc_supervisor, island-local, not from the HPC       |
| `/si/internal/island_mode`            | `autoware_safety_island_msgs::msg::IslandMode`      | D16  | The MRM request of `N3` si_state_machine; added on the island     |
| `/system/mrm/pull_over_manager/*`     | `OperateMrm`, `MrmBehaviorStatus`                   | D11  | Kept for `N18` (WP6); `use_pull_over` stays false until it exists |

`N3`'s mode is the MRM request (D16): `MRM_EXECUTE` and `MRM_COMPLETE`
request an MRM and leave the behaviour to the availability, as Autoware
selects it; `EMERGENCY_STOP` (B4) forces the emergency stop. `SAFE_STOP`
requests none: the vehicle is at standstill and `I5` secures it (design V1.0
sections 3.1 and 6.3), so the MRM state is `MRM_SUCCEEDED` there, whatever
the availability says. The handler sends no OperateMrm call in `SAFE_STOP`:
`I6` keeps its last order until `I3` selects the stop mode over it, and the
hazard lamps stay on. A mode after `SAFE_STOP` that requests an MRM (a new
`BLACKOUT`) starts a new one: `MRM_OPERATING` and a new OperateMrm call. An input that turns the handler's state into an emergency
runs the handler's step at once, so the OperateMrm call does not wait for
the next tick (the `call_mrm` path of the contract); the availability's
timeout is still checked on the tick.

### Parameters

Two values on the island differ from Autoware's:

| Parameter                             | Autoware | Island | Set in                                              | Why                                                                                                                                                                                                                                                                                              |
| :------------------------------------ | :------- | :----- | :-------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `timeout_operation_mode_availability` | 0.5 s    | 0.02 s | the bringup's `launch/nodes/mrm_handler.launch.xml` | Autoware's value gives 500 ms detection + 40 ms reaction = 540 ms against the 70 ms FTTI of `hpc_loss`. `hpc_loss` leaves 30 ms for detection (70 ms less the 20 ms decision and 20 ms command stages, design V1.0 section 9.2); the 10 ms tick adds up to one period, so the age limit is 20 ms |
| `update_rate`                         | 10 Hz    | 100 Hz | `config/mrm_handler.param.yaml`                     | The P0 cycle (design V1.0 section 9.1); the availability age is checked on the tick, so a 10 Hz tick alone adds 100 ms                                                                                                                                                                           |

The contract checker proves the timeout against the budget: the bringup's
`safety_floor.contract.yaml` accepts the island's value, and
`safety_floor.expect` runs the same check with Autoware's 0.5 s and
requires the `fault-reaction-time` refusal (`scripts/check_contracts.sh`,
the `contract-check` job).

### In the deployment images

`system.launch.xml` includes this node, so every deployment image runs it, and
the host test images run it with their scripts.

### Before the first availability

As in Autoware, the handler waits until it has received an availability and
the emergency-stop status. Until then it publishes nothing and acts on
neither the availability timeout nor `N3`'s MRM request, so it depends on
`N2` publishing the availability also with the HPC silent.

### Deviations from Autoware

Each change and why. nano-ros gaps are reported to nano-ros; the change
here lasts until the gap is closed.

| Change                                                                                                                                                               | Why                                                                                                                                                                                                                                                                   |
| :------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `autoware::agnocast_wrapper` replaced by `rclcpp` (`Node`, `Subscription`, `Publisher`, `TimerBase`, `create_timer`)                                                 | nano-ros has no agnocast; the wrapper without agnocast is plain `rclcpp`, which is what this writes out                                                                                                                                                               |
| Polling subscribers are `rclcpp::PollingSubscription`, created in the constructor; `take_data()` is unchanged                                                        | nano-ros's analog of the polling subscriber; it is created through the node, so not in a member initializer                                                                                                                                                           |
| The constructor takes `rclcpp::NodeHandle`; `RCLCPP_COMPONENTS_REGISTER_NODE` is dropped                                                                             | nano-ros's image entry constructs a component as `Class(rclcpp::NodeHandle)` (nano-ros gap: the stock `Class(const rclcpp::NodeOptions &)`)                                                                                                                           |
| The OperateMrm clients are `rclcpp::Owned<rclcpp::PollClient<OperateMrm>>`, without callback groups                                                                  | nano-ros's `create_client(name, qos)` returns that type and has no `(name, qos, group)` overload (nano-ros gap); one executor serialises the callbacks anyway                                                                                                         |
| `requestMrmBehavior` sends the request and returns; `checkMrmBehaviorResponses` takes the response, or the timeout, at the next ticks                                | Autoware waits for the response inside the timer callback. On one nano-ros executor the server cannot run while the client's callback waits: measured on the host, every call timed out and the handler went to `MRM_FAILED`. A failed call is handled one tick later |
| `MrmState::_behavior_type` and `OperationModeState::_mode_type` are written `decltype(...::behavior)` and `decltype(...::mode)`                                      | nano-ros's generated messages have no `_<field>_type` aliases (nano-ros gap)                                                                                                                                                                                          |
| `RCLCPP_*_THROTTLE(logger, clock, ms, ...)` is `RCLC_LOG_*_THROTTLE(logger, ms, ...)`                                                                                | nano-ros refuses the clock argument of the throttle macros; it throttles on its own steady clock, which the island's node clock is                                                                                                                                    |
| `CMakeLists.txt`: `ament_cmake_auto` and `nros_components_register_node` with the literal target name, instead of `autoware_package()` and the agnocast registration | nano-ros builds ament packages; its metadata probe takes the target argument literally, so `${PROJECT_NAME}` does not work (nano-ros gap)                                                                                                                             |
| The `IslandMode` input, `isMrmRequested`, `isEmergencyStopRequested` and `callMrmOnArrival`                                                                          | The island's MRM request (D16) and the on-arrival path, above                                                                                                                                                                                                         |
| `isMrmEnded`: in `SAFE_STOP`, `updateMrmState` holds `MRM_SUCCEEDED` and `isEmergency` stays true; leaving it for a requested MRM goes to `MRM_OPERATING`            | `SAFE_STOP` ends the MRM (design V1.0 sections 3.1 and 6.3, issue #145): `I5` secures the standstill, so no emergency stop is requested there, and a new `BLACKOUT` operates `I6` again                                                                               |
| `config/` and the schema's default: `update_rate` 100                                                                                                                | Parameters, above                                                                                                                                                                                                                                                     |
| No `launch/` and no `design/`                                                                                                                                        | The bringup launches the node (`launch/nodes/mrm_handler.launch.xml`) and its contract states the interface                                                                                                                                                           |
| One `RCLCPP_INFO` at the end of the constructor (`MRM handler up: ...`)                                                                                              | The deployment images' `expect.toml` sees the node up                                                                                                                                                                                                                 |
| The operation mode state and the gear command are callback subscriptions that keep the newest message, not polling subscribers                                       | They are E2E interfaces of the HPC (`e2e: required`), received as companion frames, and nano-ros refuses a polling subscription on a companion topic: its buffer has no room for the frame                                                                            |

Autoware ships no unit tests for this package at 0.53.2 (its `test_depend`
is `ament_lint_auto` only); pre-commit runs `clang-format` and `cpplint` on
it here.
