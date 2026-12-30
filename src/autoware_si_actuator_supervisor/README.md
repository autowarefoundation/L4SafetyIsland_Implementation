# autoware_si_actuator_supervisor

## Purpose

Island node `N9` `si_actuator_supervisor` (design V1.0 sections 6.1 and 8.3,
[WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 3): checks
that the actuators do what the gate commands. It compares the command of `I1`
(F6) with what `I16` reports the vehicle achieved (F5) and reports
`ACTUATOR_NOT_TRACKING` to `N8` (D22), which enters B4 directly on it (section
3.1; `N8`'s reaction table).

## Inner-workings / Algorithms

The logic is `si_nodes::actuator_supervisor::ActuatorSupervisor`, a pure step
function in `crates/si-nodes`. This package binds it to nano-ros endpoints:
the subscriptions keep the newest command and the newest of each status since
the previous step, and the 100 Hz timer steps the logic.

**Engagement.** An axis is supervised while the vehicle's control mode
(`ControlModeReport`) lets the island drive it: steering in `AUTONOMOUS` and
`AUTONOMOUS_STEER_ONLY`, the longitudinal axis in `AUTONOMOUS` and
`AUTONOMOUS_VELOCITY_ONLY`. Nothing is supervised before the first autonomous
mode. `MANUAL` is the driver's override: supervision ends, no fault.

| Check                     | Fault when                                                                                                                                           | Cause in the log                               |
| :------------------------ | :--------------------------------------------------------------------------------------------------------------------------------------------------- | :--------------------------------------------- |
| Feedback                  | A driven axis's report (steering: `SteeringReport`; longitudinal: `VelocityReport` and `ActuationReportStamped`) is silent for `feedback_timeout_ms` | `... report lost`                              |
| Availability (EPS, drive) | The control mode drops an axis the island drove, for anything but `MANUAL`, for `availability_debounce_ms`                                           | `steering (EPS) availability lost`, ...        |
| Brake                     | Commanded deceleration at least `brake_demand_mmps2`, moving, and `brake_report` below `brake_report_min_milli` for `brake_response_time_ms`         | `brake report below its minimum under braking` |
| Response time             | An error beyond the tolerance, and the achieved value not `*_min_progress_*` closer to the command within `*_response_time_ms`                       | `steering did not respond`, ...                |
| Mismatch                  | An error beyond the tolerance for `*_settle_time_ms`                                                                                                 | `steering beyond tolerance`, ...               |

The steering compares `SteeringReport.steering_tire_angle` with
`Control.lateral.steering_tire_angle`. The longitudinal axis compares
`Control.longitudinal.acceleration` with the reported speed differentiated
over `accel_window_ms`. A command older than `command_timeout_ms` is not
compared. At standstill (`standstill_speed_mmps`) a command that does not
accelerate tracks, and the brake report is not read.

The first cause holds for the drive cycle; `ACTUATOR_NOT_TRACKING` goes to
`N8` once, on the step it is found, at `SEVERITY_BLACKOUT` (source 9). Every
cause is the same code: `FaultEvent` carries no detail, and the log line
names the cause.

## Inputs / Outputs

### Input

| Name                               | Type                                               | Description                                                     |
| :--------------------------------- | :------------------------------------------------- | :-------------------------------------------------------------- |
| `/si/command/control_cmd`          | `autoware_control_msgs/msg/Control`                | The command of `I1` (F6)                                        |
| `/vehicle/status/velocity_status`  | `autoware_vehicle_msgs/msg/VelocityReport`         | Speed (F5, from `I16`), 100 Hz                                  |
| `/vehicle/status/steering_status`  | `autoware_vehicle_msgs/msg/SteeringReport`         | Steering tire angle (F5), 100 Hz                                |
| `/vehicle/status/actuation_status` | `autoware_vehicle_msgs/msg/ActuationReportStamped` | `brake_report`, the brake-pressure signal (F5), 100 Hz          |
| `/vehicle/status/control_mode`     | `autoware_vehicle_msgs/msg/ControlModeReport`      | Which axes the island drives; the EPS availability (F5), 100 Hz |

### Output

| Name                       | Type                                         | Description                                                  |
| :------------------------- | :------------------------------------------- | :----------------------------------------------------------- |
| `/si/internal/fault_event` | `autoware_safety_island_msgs/msg/FaultEvent` | `ACTUATOR_NOT_TRACKING`, source 9, `SEVERITY_BLACKOUT` (D22) |

The output is stamped with ROS time; input arrivals are taken on the island's
monotonic clock. The rates are in the node's contract,
[si_actuator_supervisor.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_actuator_supervisor.contract.yaml).
The node runs in partition P1 (design V1.0 section 9.1), its callback group
`main` bound to `p1` in the bringup's `system.toml`.

## Parameters

Declared once in [schema/si_actuator_supervisor.schema.json](schema/si_actuator_supervisor.schema.json),
defaults in [config/si_actuator_supervisor.param.yaml](config/si_actuator_supervisor.param.yaml);
the bringup's branch files set them (`config/<branch>/si_actuator_supervisor.param.yaml`).
Integers in milli-units, as nano-ros parameters are read.

| Name                       | Default | Description                                                 |
| :------------------------- | ------: | :---------------------------------------------------------- |
| `feedback_timeout_ms`      |      50 | Silence of a driven axis's feedback that is non-response    |
| `command_timeout_ms`       |     200 | Age of the command beyond which nothing is compared         |
| `availability_debounce_ms` |     100 | How long the control mode may drop a driven axis            |
| `steer_tolerance_mrad`     |      50 | Largest steering tire angle error that tracks               |
| `steer_response_time_ms`   |     300 | Time the steering has to move toward the command            |
| `steer_min_progress_mrad`  |      10 | How far it must move in that time                           |
| `steer_settle_time_ms`     |    1000 | Longest a steering error may stay beyond the tolerance      |
| `accel_tolerance_mmps2`    |    1000 | Largest acceleration error that tracks                      |
| `accel_response_time_ms`   |     500 | Time the acceleration has to move toward the command        |
| `accel_min_progress_mmps2` |     300 | How far it must move in that time                           |
| `accel_settle_time_ms`     |    1500 | Longest an acceleration error may stay beyond the tolerance |
| `accel_window_ms`          |     200 | Window the speed is differentiated over (at most 640)       |
| `standstill_speed_mmps`    |     100 | Speed at or below which the vehicle stands                  |
| `brake_demand_mmps2`       |    1000 | Commanded deceleration from which the brake must act        |
| `brake_report_min_milli`   |      50 | Least `brake_report` under that demand, thousandths         |
| `brake_response_time_ms`   |     300 | Time the brake report has to reach its minimum              |

**Every value is PROVISIONAL.** Design V1.0 states no tolerance or response
time for `N9`; section 9.2 calls the actuator response vehicle-specific. The
values are set against a vehicle with a 0.1 s steering lag and a 0.25 s
longitudinal lag and the gate's rate limits, and are to be set on the golf
cart's recorded traffic with `I16` (#3). A missing or invalid parameter
leaves every bound at zero: the node then reports the actuators not tracking
on the first autonomous step, and logs an error.

## Assumptions / Known limits

- **Brake pressure is `ActuationReport.brake_report`.** Autoware's vehicle
  messages carry no brake pressure as such; `brake_report` is the vehicle's
  own brake feedback on its own scale, which `I16` must publish (its
  contract declares it). A vehicle that brakes on its drive motor alone has
  no brake report to check; set `brake_report_min_milli` to 0 there, and the
  acceleration check alone remains.
- **EPS availability is the control mode.** No Autoware vehicle message
  carries an EPS status; a vehicle whose EPS fails reports
  `AUTONOMOUS_VELOCITY_ONLY`, `DISENGAGED` or `NOT_READY`, and `I16` maps
  its EPS fault to one of them.
- **Fast steering ramps.** With a 0.1 s steering lag, a command ramp faster
  than 0.5 rad/s (the gate allows 1 rad/s) for longer than
  `steer_settle_time_ms` is reported as a mismatch. On the road the island's
  commands stay well below it; parking is not in WP3.
- **One fault per drive cycle.** The escalation of a non-response during B4
  to the gate's built-in stop and the FSI line (design V1.0 sections 3.1 B4
  and 5.3 step 3c) is outside the node graph and not part of this package.
- **No recorded data.** The no-false-positive test runs on a synthetic drive
  (`platforms/host/tests/actuator_supervisor.rs`); the repository has no
  recorded golf-cart traffic yet.
- **Not in the deployment images yet.** `I16`, the producer of F5, does not
  exist (#3); `safety_floor.launch.xml` includes the node, and the host image
  `host_test_actuator_supervisor` runs it.

## Build and test

```bash
cargo test -p si-nodes actuator_supervisor                  # the step function
cargo test -p si-platform-host --test actuator_supervisor   # scripted vehicle, fault into N8
nros run autoware_safety_island_bringup:host_test_actuator_supervisor --expect "actuator_supervisor_script: PASS"
```
