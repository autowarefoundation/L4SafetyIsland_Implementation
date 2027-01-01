# autoware_si_mrm_planner

## Purpose

Island node `N7` `si_mrm_planner` (design V1.0 sections 4.2, 6.1 and 6.3,
[PLAN-S32Z2.md](../../docs/PLAN-S32Z2.md) WP4): the bounded MRM trajectory
and its deceleration ramp. When `N3` runs the bounded stop, the node stops
the vehicle in its lane along the last valid trajectory of `N1`, and emits a
bounded `Trajectory` (at most 50 points) for `I13`, the gear for `I1` and
its state, standstill reached included, for `N3`.

Decision Q6: the hazard lamps stay with `I7`; `N7` owns the MRM longitudinal
ramp (section 3.1 B2 deselects `I9`-`I11`), so each point of the trajectory
carries the ramp's speed and acceleration.

## Inner-workings / Algorithms

The logic is `si_nodes::mrm_planner::MrmPlanner`, a pure step function in
`crates/si-nodes`. This package binds it to nano-ros endpoints: the
subscriptions keep the newest of each input since the previous step, and the
50 Hz timer steps the logic.

**Activation.** The node is active while `N3`'s mode is `MRM_PREPARE`,
`MRM_EXECUTE` or `MRM_COMPLETE`. On activation it freezes the newest
trajectory of `N1` as the path (later trajectories are ignored until the
episode ends) and starts the ramp. Any other mode resets it. `LANE_KEEP_HOLD`
(B2) does not activate it: the `v_odd` descent and the `v_hold` ramp are a
later issue (M6), and the B2 guard stays closed until then.

**Ramp.** A jerk-limited deceleration to standstill, anchored at activation:
from the ego speed and acceleration of `N4` (a positive acceleration starts
from zero), the deceleration ramps in at `jerk_mmps3` to
`deceleration_mmps2`, holds, and ramps out so the speed and the acceleration
reach zero together. Its speed never rises.

**Trajectory.** From the ego's projection on the path to the ramp's stop
point, spread over at most 50 points no closer than `min_point_spacing_mm`.
Each point carries the path's position and heading, the ramp's speed,
acceleration and time to it, the front wheel angle of the path's curvature
(`front_wheel_angle_rad`, over `wheelbase_mm`) and the heading rate at that
speed. At standstill the trajectory is two points at rest.

**Hard bounds** (section 9.4: `N7` applies them at generation time). Every
trajectory is checked before it is published, from its points alone:

| Bound                | Holds when                                                                             |
| :------------------- | :------------------------------------------------------------------------------------- |
| Points               | 2 to 50 finite points                                                                  |
| Speed                | not negative, never rising along the trajectory                                        |
| Deceleration         | every acceleration within `[-deceleration_mmps2, 0]`                                   |
| Jerk                 | the acceleration changes by at most `jerk_mmps3` per second of the ramp between points |
| Lateral acceleration | speed^2 x curvature at most `max_lateral_acceleration_mmps2` at every point            |
| Steering rate        | the front wheel angle changes by at most `max_steering_rate_mradps` per second of ramp |

A path the ramp cannot follow inside them is refused, never bent to fit.

**Refusal.** The stop is refused for the episode, with no trajectory and no
gear, when there is no trajectory at activation or it is older than
`path_max_age_ms`; when the ego state is missing or older than
`ego_timeout_ms`; when the ego is farther than `max_path_offset_mm` from the
path; when the path ends before the stop point; or when a bound is broken.
The state reports `MRM_FAILED` so that `N3` can take B4. The ego's heading
is no substitute path: section 3.1 B2 withdraws the heading tube.

**Gear and standstill.** While the ramp runs the gear is `DRIVE`. Once the
ramp has ended and the ego speed is at most `standstill_speed_mmps`, the
state reports `MRM_SUCCEEDED` (standstill reached) and the gear is `PARK`.

## Inputs / Outputs

### Input

| Name                       | Type                                           | Description                                           |
| :------------------------- | :--------------------------------------------- | :---------------------------------------------------- |
| `/si/internal/island_mode` | `autoware_safety_island_msgs/msg/IslandMode`   | `N3`'s mode, the activation (D17)                     |
| `/si/verified/trajectory`  | `autoware_planning_msgs/msg/Trajectory`        | The last valid trajectory of `N1` (B5), its positions |
| `/si/ego/kinematic_state`  | `nav_msgs/msg/Odometry`                        | `N4`'s ego position and speed (badge E)               |
| `/si/ego/acceleration`     | `geometry_msgs/msg/AccelWithCovarianceStamped` | `N4`'s ego acceleration, the ramp's start             |

### Output

| Name                             | Type                                    | Description                                                                                     |
| :------------------------------- | :-------------------------------------- | :---------------------------------------------------------------------------------------------- |
| `/si/fallback/trajectory`        | `autoware_planning_msgs/msg/Trajectory` | The bounded MRM trajectory for `I13` (E13), at most 50 points, in `map`                         |
| `/si/fallback/gear_cmd`          | `autoware_vehicle_msgs/msg/GearCommand` | `DRIVE`, then `PARK` at standstill, for `I1`'s fallback source (E6)                             |
| `/si/internal/mrm_planner/state` | `autoware_adapi_v1_msgs/msg/MrmState`   | `NORMAL`, `MRM_OPERATING`, `MRM_SUCCEEDED` (standstill reached) or `MRM_FAILED`, for `N3` (D17) |

The trajectory and the gear are published while the node is active and has
not refused the stop; the state every tick. Outputs are stamped with ROS
time; input arrivals are taken on the island's monotonic clock. The rates are
in the node's contract,
[si_mrm_planner.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_mrm_planner.contract.yaml).
The node runs in partition P1 (design V1.0 section 9.1), its callback group
`main` bound to `p1` in the bringup's `system.toml`.

## Parameters

Declared once in [schema/si_mrm_planner.schema.json](schema/si_mrm_planner.schema.json),
defaults in [config/si_mrm_planner.param.yaml](config/si_mrm_planner.param.yaml);
the bringup's branch files set them (`config/<branch>/si_mrm_planner.param.yaml`).
Integers in milli-units, as nano-ros parameters are read.

| Name                             | Default | Description                                        |
| :------------------------------- | ------: | :------------------------------------------------- |
| `deceleration_mmps2`             |    2000 | The ramp's deceleration, and its bound             |
| `jerk_mmps3`                     |    1000 | The ramp's jerk, and its bound                     |
| `max_lateral_acceleration_mmps2` |    2000 | Bound on the lateral acceleration                  |
| `max_steering_rate_mradps`       |     300 | Bound on the front wheel angle's rate              |
| `wheelbase_mm`                   |    2790 | Turns curvature into a front wheel angle           |
| `max_path_offset_mm`             |    1000 | Farthest the ego may be from the path              |
| `min_point_spacing_mm`           |    1000 | Least spacing of the trajectory's points           |
| `standstill_speed_mmps`          |     100 | Ego speed at or below which standstill is reached  |
| `ego_timeout_ms`                 |     100 | Age of `N4`'s ego state beyond which it is lost    |
| `path_max_age_ms`                |    1000 | Oldest the trajectory of `N1` may be at activation |

**Every value is PROVISIONAL.** Design V1.0 names the bounds (sections 6.3
and 9.4) without values. The deceleration follows section 3.1 B2's fallback
deceleration of at most 2 m/s^2 (open decision 14); the wheelbase is the
gate's; the rest are set so that a lane at the design's city and highway
speeds stops inside them, and are to be set on the golf cart. A missing or
invalid parameter leaves every bound and timeout at zero: the node then
refuses every stop, and logs an error.

## Assumptions / Known limits

- **The remembered trajectory is the path.** The corridor of `N5` (D8) and
  the refuge of `N18` (D10, the pull-over path, M3) are not inputs yet; the
  node stops along the geometry of the last valid trajectory and ignores
  its speeds.
- **Not obstacle-aware yet.** `N16`'s free space and nearest obstacle (C17)
  join with WP5: the ramp then shortens for an in-path obstacle, and falls
  back to this fixed ramp when `N16` is stale (section 6.1).
- **Open loop in time.** The ramp runs from activation whatever the vehicle
  does; each trajectory starts at the ego's projection with the ramp's
  current speed. A vehicle that does not follow is `N9`'s to report.
- **The bounds are on the emitted points.** The curvature is the circle
  through each point and its neighbours, so the steering rate depends on
  the point spacing; the rate from the vehicle's present steering angle to
  the path's is not checked.
- **Forward only.** The gear is `DRIVE` until standstill, whatever gear was
  engaged before.
- **Not in the deployment images yet.** `I13`, which tracks the trajectory,
  is not ported (#10), and `I3` does not select the gate's fallback source;
  the host image `host_test_mrm_planner` runs the node alone.

## Build and test

```bash
cargo test -p si-nodes mrm_planner                          # the step function
cargo test -p si-nodes --test mrm_planner_properties        # never outside the hard bounds
cargo test -p si-platform-host --test mrm_planner           # closed loop with a pure-pursuit stand-in for I13
nros run autoware_safety_island_bringup:host_test_mrm_planner --expect "mrm_planner_script: PASS"
```
