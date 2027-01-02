# autoware_si_vehicle_state_estimator

## Purpose

Island node `N4` `si_vehicle_state_estimator` (design V1.0 sections 6.1 and
8.1, [WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 3):
the island's own ego state (badge E), independent of the HPC. It dead-reckons
from the chassis signals (A4, through `I16`) and the island IMU where fitted,
and arbitrates the HPC's reference odometry (B9): the reference while it
agrees, the island alone on its loss or divergence (section 8.1). The
message-flow catalogue's note 7 draws `N4` as that arbiter (decision Q6, to be
confirmed with the WG).

## Inner-workings / Algorithms

The logic is `si_nodes::vehicle_state_estimator::VehicleStateEstimator`, a
pure step function in `crates/si-nodes`. This package binds it to nano-ros
endpoints: the subscriptions keep the newest chassis status, IMU sample and
reference since the previous step, and the 100 Hz timer steps the logic and
publishes.

**Dead reckoning.** Speed is the chassis longitudinal velocity. The yaw rate
and the longitudinal acceleration come from the IMU while it reports within
`imu_timeout_ms`, else from the chassis: the ESC yaw rate
(`VelocityReport.heading_rate`) and the derivative of the chassis speed. The
pose is integrated at the mid-interval heading. Without a chassis status
within `chassis_timeout_ms` nothing is published.

**Covariance.** Twist and acceleration carry the variance of the source in
use; the pose adds, each step, the variance of the step's displacement and
heading increment. A lost IMU therefore widens the yaw-rate and acceleration
variance at once and the pose variance over time. Before the first reference
the pose variance is `1e6` (the island knows its motion, not where it is).

| Pose source              | When                                                                     |
| :----------------------- | :----------------------------------------------------------------------- |
| reference                | A reference within `reference_timeout_ms`, dead-reckoned to the step     |
| island, `no_reference`   | No reference since boot                                                  |
| island, `reference_lost` | The reference silent beyond its timeout; it is taken again on its return |
| island, `diverged`       | A failed cross-check; held for the drive cycle                           |

**Cross-check.** A second track is anchored on the reference once per
`check_window_ms` and dead-reckoned like the ego state. At the end of the
window the reference must lie within `max_position_error_mm` and
`max_yaw_error_mrad` of it; the window then restarts on that reference. Each
reference speed must also match the chassis speed within
`max_speed_error_mmps`, with `speed_mismatch_count` consecutive misses
allowed. On a failure the pose continues from the check track (the last
reference that passed), and `ODOMETRY_DIVERGED` goes to `N8` once, on the
step of the transition, at `SEVERITY_DEGRADE`. `N8` degrades (its reaction
table, PROVISIONAL: the design names no reaction).

## Inputs / Outputs

### Input

| Name                              | Type                                       | Description                                                      |
| :-------------------------------- | :----------------------------------------- | :--------------------------------------------------------------- |
| `/vehicle/status/velocity_status` | `autoware_vehicle_msgs/msg/VelocityReport` | Chassis speed and ESC yaw rate (A4, from `I16`), 100 Hz          |
| `/si/sensing/imu`                 | `sensor_msgs/msg/Imu`                      | Island IMU (A4), 100 Hz, where fitted                            |
| `/localization/kinematic_state`   | `nav_msgs/msg/Odometry`                    | HPC reference odometry (B9), E2E checked in the transport, 50 Hz |

### Output

| Name                       | Type                                           | Description                                              |
| :------------------------- | :--------------------------------------------- | :------------------------------------------------------- |
| `/si/ego/kinematic_state`  | `nav_msgs/msg/Odometry`                        | Island ego state (badge E), `map` -> `base_link`, 100 Hz |
| `/si/ego/acceleration`     | `geometry_msgs/msg/AccelWithCovarianceStamped` | Longitudinal acceleration (badge E), 100 Hz              |
| `/si/internal/fault_event` | `autoware_safety_island_msgs/msg/FaultEvent`   | `ODOMETRY_DIVERGED`, source 4, on the divergence         |

Outputs are stamped with ROS time; input arrivals are taken on the island's
monotonic clock. The rates are in the node's contract,
[si_vehicle_state_estimator.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_vehicle_state_estimator.contract.yaml).

## Parameters

Declared once in [schema/si_vehicle_state_estimator.schema.json](schema/si_vehicle_state_estimator.schema.json),
defaults in [config/si_vehicle_state_estimator.param.yaml](config/si_vehicle_state_estimator.param.yaml);
the bringup's branch files set them (`config/<branch>/si_vehicle_state_estimator.param.yaml`).
Integers in milli-units, as nano-ros parameters are read.

| Name                            | Type    | Description                                          |
| :------------------------------ | :------ | :--------------------------------------------------- |
| `chassis_timeout_ms`            | integer | Chassis silence after which there is no ego state    |
| `imu_timeout_ms`                | integer | IMU silence after which the chassis alone is used    |
| `reference_timeout_ms`          | integer | Reference silence after which it counts as lost      |
| `check_window_ms`               | integer | The length of one pose cross-check                   |
| `max_position_error_mm`         | integer | Position bound at the end of a check window          |
| `max_yaw_error_mrad`            | integer | Yaw bound at the end of a check window               |
| `max_speed_error_mmps`          | integer | Bound between the reference and chassis speed        |
| `speed_mismatch_count`          | integer | Consecutive speed misses that make a divergence      |
| `speed_sd_mmps`                 | integer | Standard deviation of the chassis speed              |
| `imu_yaw_rate_sd_mradps`        | integer | Standard deviation of the IMU yaw rate               |
| `chassis_yaw_rate_sd_mradps`    | integer | Standard deviation of the ESC yaw rate               |
| `imu_acceleration_sd_mmps2`     | integer | Standard deviation of the IMU acceleration           |
| `chassis_acceleration_sd_mmps2` | integer | Standard deviation of the chassis speed's derivative |

All values are PROVISIONAL (the schema says why). A missing or invalid
parameter leaves the node without a configuration: it then publishes no ego
state, and logs an error.

## Assumptions / Known limits

- **Detection floor.** A reference that walks slower than
  `max_position_error_mm` per `check_window_ms` (1 m/s with the defaults)
  passes every window: the window bounds how far the island's own drift may
  accumulate. A tighter floor needs a longer window or a smaller bound, both
  set against the island's drift on the target's sensors (WP1).
- **Planar.** Pose is x, y and yaw; no pitch, roll or lateral slip. The IMU's
  longitudinal acceleration is used as is, gravity on a slope included.
- **Steering unused.** The ESC yaw rate carries the turn; the steering report
  is not read. A vehicle without an ESC yaw rate needs a bicycle-model yaw
  rate from steering and wheelbase (`I16` per vehicle, #3).
- **No GNSS.** The island GNSS (rank 4, where fitted) is not read yet.
- **Divergence is latched for the drive cycle.** Taking the reference again
  is a recovery decision (`N2`'s recovery verdict, WP9), not this node's.
- **Not in the deployment images yet.** No consumer of badge E exists until
  `I9` (#2) and WP4; the host image `host_test_vehicle_state` runs this node.

## Build and test

```bash
cargo test -p si-nodes vehicle_state_estimator          # the step function
cargo test -p si-platform-host --test vehicle_state     # scripted vehicle, divergence to N8
nros run autoware_safety_island_bringup:host_test_vehicle_state --expect "vehicle_state_script: PASS"
```
