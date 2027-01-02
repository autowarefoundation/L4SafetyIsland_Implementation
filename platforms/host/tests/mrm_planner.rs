// Copyright 2026 The Autoware Foundation
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! `N7` `si_mrm_planner` on its node package's parameters, in closed loop
//! with a kinematic vehicle that tracks its trajectory.
//!
//! `I13` (`pure_pursuit`, #10) is not ported yet, so the tracker here is a
//! stand-in with the same law: pure pursuit on the trajectory's points for
//! the steering, and the trajectory's acceleration with a speed feedback for
//! the longitudinal axis (decision Q6: `N7` owns the ramp), through actuator
//! lags. It shows that the bounded trajectory can be tracked inside a
//! corridor; the acceptance test proper runs `I13` once it exists.

use core::time::Duration;

use si_core::island_mode::Mode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::mrm_planner::{
    Ego, Gear, MAX_PATH_POINTS, MrmPlanner, Path, PlannerConfig, PlannerInput, Status,
    TrajectoryPoint,
};

/// The node package's defaults, the parameters every branch starts from.
const NODE_PARAMS: &str =
    include_str!("../../../src/autoware_si_mrm_planner/config/si_mrm_planner.param.yaml");

/// `N7`'s tick (its contract: 50 Hz) and the vehicle's integration step.
const TICK_MS: u64 = 20;
const INTEGRATION_STEPS: u32 = 4;
/// PROVISIONAL: the corridor the tracked path must stay within, m. Design
/// V1.0 section 3.1 B2 leaves the threshold to be declared.
const CORRIDOR: f64 = 0.5;
/// The stand-in tracker and vehicle.
const LOOKAHEAD_MIN: f64 = 4.0;
const LOOKAHEAD_TIME: f64 = 0.8;
const SPEED_GAIN: f64 = 0.5;
const STEER_LAG: f64 = 0.1;
const STEER_RATE: f64 = 0.5;
const ACCEL_LAG: f64 = 0.25;

fn param(name: &str) -> u32 {
    let value = NODE_PARAMS
        .lines()
        .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':'))
        .unwrap_or_else(|| panic!("{name} is not in the parameter file"));
    value.trim().parse().expect("an integer")
}

fn thousandths(name: &str) -> f64 {
    f64::from(param(name)) * 1.0e-3
}

fn config() -> PlannerConfig {
    PlannerConfig {
        deceleration: thousandths("deceleration_mmps2"),
        jerk: thousandths("jerk_mmps3"),
        max_lateral_acceleration: thousandths("max_lateral_acceleration_mmps2"),
        max_steering_rate: thousandths("max_steering_rate_mradps"),
        wheelbase: thousandths("wheelbase_mm"),
        max_path_offset: thousandths("max_path_offset_mm"),
        min_point_spacing: thousandths("min_point_spacing_mm"),
        standstill_speed: thousandths("standstill_speed_mmps"),
        ego_timeout: Duration::from_millis(u64::from(param("ego_timeout_ms"))),
        path_max_age: Duration::from_millis(u64::from(param("path_max_age_ms"))),
    }
}

/// A path at 1 m spacing whose curvature at `s` is `curvature(s)`.
fn path_of(curvature: impl Fn(f64) -> f64) -> Path {
    let mut path = Path::new();
    let (mut x, mut y, mut yaw) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..MAX_PATH_POINTS {
        assert!(path.push(x, y));
        yaw += curvature(f64::from(u32::try_from(i).expect("small")));
        x += yaw.cos();
        y += yaw.sin();
    }
    path
}

/// The distance from `(x, y)` to the path.
fn off_path(path: &Path, x: f64, y: f64) -> f64 {
    path.as_slice()
        .windows(2)
        .map(|w| {
            let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
            let length = dx.hypot(dy);
            let along = (((x - w[0].x) * dx + (y - w[0].y) * dy) / length).clamp(0.0, length);
            (x - w[0].x - dx * along / length).hypot(y - w[0].y - dy * along / length)
        })
        .fold(f64::INFINITY, f64::min)
}

/// The stand-in for `I13`: the front wheel angle toward the point one
/// lookahead down the trajectory, and the acceleration to command.
fn track(points: &[TrajectoryPoint], vehicle: &Vehicle, wheelbase: f64) -> (f64, f64) {
    let lookahead = (vehicle.speed * LOOKAHEAD_TIME).max(LOOKAHEAD_MIN);
    let target = points
        .iter()
        .find(|p| (p.x - vehicle.x).hypot(p.y - vehicle.y) >= lookahead)
        .or(points.last())
        .expect("a point");
    let (dx, dy) = (target.x - vehicle.x, target.y - vehicle.y);
    let distance = dx.hypot(dy).max(1.0e-3);
    let alpha = dy.atan2(dx) - vehicle.yaw;
    let steering = (2.0 * wheelbase * alpha.sin() / distance.max(lookahead)).atan();
    let first = points[0];
    let acceleration = first.acceleration + SPEED_GAIN * (first.velocity - vehicle.speed);
    (steering, acceleration)
}

#[derive(Clone, Copy, Debug, Default)]
struct Vehicle {
    x: f64,
    y: f64,
    yaw: f64,
    speed: f64,
    acceleration: f64,
    steering: f64,
}

struct Outcome {
    worst_offset: f64,
    standstill_at: Option<u64>,
    parked: bool,
    refused: Option<Status>,
}

/// Cruises on the path at `speed` to 1 s, then `N3` runs the bounded stop.
fn run(path: &Path, speed: f64, initial_steering: f64) -> Outcome {
    let config = config();
    let mut node = MrmPlanner::new(config);
    let mut vehicle = Vehicle {
        speed,
        steering: initial_steering,
        ..Vehicle::default()
    };
    let mut outcome = Outcome {
        worst_offset: 0.0,
        standstill_at: None,
        parked: false,
        refused: None,
    };
    let dt =
        f64::from(u32::try_from(TICK_MS).expect("small")) * 1.0e-3 / f64::from(INTEGRATION_STEPS);
    for tick in 1..=2_000u64 {
        let t = tick * TICK_MS;
        let now = Instant::from_nanos(t * 1_000_000);
        let mode = if t < 1_000 {
            Mode::AdsActive
        } else {
            Mode::MrmExecute
        };
        let input = PlannerInput {
            mode: Some(mode),
            path: Some((now, *path)),
            ego: Some((
                now,
                Ego {
                    x: vehicle.x,
                    y: vehicle.y,
                    speed: vehicle.speed,
                },
            )),
            acceleration: Some((now, vehicle.acceleration)),
        };
        let output = node.step(&input, now);
        if let Status::Refused(_) = output.status {
            outcome.refused = Some(output.status);
            return outcome;
        }
        let command = output
            .trajectory
            .as_ref()
            .map_or((initial_steering, 0.0), |trajectory| {
                track(trajectory.as_slice(), &vehicle, config.wheelbase)
            });
        if output.status == Status::Standstill && outcome.standstill_at.is_none() {
            outcome.standstill_at = Some(t);
        }
        outcome.parked |= output.gear == Some(Gear::Park);
        for _ in 0..INTEGRATION_STEPS {
            let wanted = (command.0 - vehicle.steering) * dt / STEER_LAG;
            vehicle.steering += wanted.clamp(-STEER_RATE * dt, STEER_RATE * dt);
            vehicle.acceleration += (command.1 - vehicle.acceleration) * dt / ACCEL_LAG;
            if vehicle.speed <= 0.0 && vehicle.acceleration < 0.0 {
                vehicle.acceleration = 0.0;
            }
            vehicle.speed = (vehicle.speed + vehicle.acceleration * dt).max(0.0);
            vehicle.x += vehicle.speed * vehicle.yaw.cos() * dt;
            vehicle.y += vehicle.speed * vehicle.yaw.sin() * dt;
            vehicle.yaw += vehicle.speed * vehicle.steering.tan() / config.wheelbase * dt;
        }
        outcome.worst_offset = outcome
            .worst_offset
            .max(off_path(path, vehicle.x, vehicle.y));
    }
    outcome
}

fn assert_tracked(outcome: &Outcome) {
    assert_eq!(outcome.refused, None);
    assert!(
        outcome.worst_offset <= CORRIDOR,
        "left the corridor by {:.3} m",
        outcome.worst_offset
    );
    assert!(outcome.standstill_at.is_some(), "no standstill reached");
    assert!(outcome.parked, "no PARK at standstill");
}

#[test]
fn a_straight_lane_at_fifteen_metres_a_second() {
    let outcome = run(&path_of(|_| 0.0), 15.0, 0.0);
    assert_tracked(&outcome);
    let at = outcome.standstill_at.expect("standstill");
    // Activation at 1 s, 9.5 s of ramp, then the vehicle's lag.
    assert!((10_500..=12_500).contains(&at), "{at}");
}

#[test]
fn a_curve_entered_through_a_transition() {
    // 20 m straight, a 40 m transition, then a 150 m radius: 1.3 m/s^2 at
    // 14 m/s.
    let curvature = |s: f64| ((s - 20.0) / 40.0).clamp(0.0, 1.0) / 150.0;
    assert_tracked(&run(&path_of(curvature), 14.0, 0.0));
}

#[test]
fn an_s_bend_in_the_city() {
    let curvature = |s: f64| (core::f64::consts::TAU * s / 120.0).sin() / 80.0;
    assert_tracked(&run(&path_of(curvature), 9.0, 0.0));
}

#[test]
fn already_in_a_curve_at_activation() {
    let radius = 120.0;
    let steering = (config().wheelbase / radius).atan();
    assert_tracked(&run(&path_of(|_| 1.0 / radius), 12.0, steering));
}
