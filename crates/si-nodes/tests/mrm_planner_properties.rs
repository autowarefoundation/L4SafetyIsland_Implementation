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

//! Property tests of `N7` `si_mrm_planner` (issue #37): it never emits a
//! profile outside its hard bounds. Random paths (curvature that varies,
//! sometimes a kink or a curve too tight for the speed), random bounds,
//! ego speeds, accelerations and offsets, a vehicle that lags the ramp,
//! dropouts of the ego state and of the activation. Every emitted
//! trajectory is checked here from its points alone, independently of the
//! node's own check.

use core::time::Duration;

use proptest::prelude::*;
use si_core::island_mode::Mode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::mrm_planner::{
    Ego, Gear, MAX_PATH_POINTS, MAX_TRAJECTORY_POINTS, MrmPlanner, Path, PlannerConfig,
    PlannerInput, Status, TrajectoryPoint,
};

const STEP_MS: u64 = 20;
const DT: f64 = 0.02;
const EPS: f64 = 1.0e-6;

#[derive(Clone, Debug)]
struct Scenario {
    config: PlannerConfig,
    spacing: f64,
    curvature_knots: Vec<f64>,
    kink: Option<(usize, f64)>,
    speed: f64,
    acceleration: f64,
    offset: f64,
    lag: f64,
    activate_at: usize,
    steps: Vec<(bool, bool, f64)>,
}

fn config() -> impl Strategy<Value = PlannerConfig> {
    (
        1.0..3.0f64,
        0.5..3.0f64,
        1.0..3.0f64,
        0.1..0.6f64,
        2.0..3.5f64,
        0.5..3.0f64,
    )
        .prop_map(
            |(deceleration, jerk, lateral, steering_rate, wheelbase, spacing)| PlannerConfig {
                deceleration,
                jerk,
                max_lateral_acceleration: lateral,
                max_steering_rate: steering_rate,
                wheelbase,
                max_path_offset: 1.0,
                min_point_spacing: spacing,
                standstill_speed: 0.1,
                ego_timeout: Duration::from_millis(100),
                path_max_age: Duration::from_millis(1_000),
            },
        )
}

prop_compose! {
    fn scenario()(
        config in config(),
        spacing in 0.5..1.5f64,
        curvature_knots in prop::collection::vec(-0.1..0.1f64, 2..8),
        kink in prop::option::weighted(0.25, (5..200usize, -0.8..0.8f64)),
        speed in 0.0..20.0f64,
        acceleration in -3.0..1.5f64,
        offset in -1.2..1.2f64,
        lag in 0.05..0.6f64,
        activate_at in 0..20usize,
        steps in prop::collection::vec(
            (prop::bool::weighted(0.97), prop::bool::weighted(0.97), -0.02..0.02f64),
            50..600,
        ),
    ) -> Scenario {
        Scenario {
            config, spacing, curvature_knots, kink, speed, acceleration, offset, lag,
            activate_at, steps,
        }
    }
}

fn path_of(scenario: &Scenario) -> Path {
    let knots = &scenario.curvature_knots;
    #[allow(clippy::cast_precision_loss)]
    let knot_length = scenario.spacing * MAX_PATH_POINTS as f64 / (knots.len() - 1) as f64;
    let mut path = Path::new();
    let (mut x, mut y, mut yaw) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..MAX_PATH_POINTS {
        assert!(path.push(x, y));
        #[allow(clippy::cast_precision_loss)]
        let position = scenario.spacing * i as f64 / knot_length;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let knot = (position as usize).min(knots.len() - 2);
        #[allow(clippy::cast_precision_loss)]
        let fraction = (position - knot as f64).clamp(0.0, 1.0);
        yaw += (knots[knot] + (knots[knot + 1] - knots[knot]) * fraction) * scenario.spacing;
        match scenario.kink {
            Some((at, angle)) if at == i => yaw += angle,
            _ => {}
        }
        x += yaw.cos() * scenario.spacing;
        y += yaw.sin() * scenario.spacing;
    }
    path
}

/// Distance and heading at `s` along `path`.
fn along(path: &Path, s: f64) -> (f64, f64, f64) {
    let points = path.as_slice();
    let mut start = 0.0;
    for w in points.windows(2) {
        let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
        let length = dx.hypot(dy);
        if s <= start + length {
            let f = ((s - start) / length).clamp(0.0, 1.0);
            return (w[0].x + dx * f, w[0].y + dy * f, dy.atan2(dx));
        }
        start += length;
    }
    let last = points[points.len() - 1];
    (last.x, last.y, 0.0)
}

/// The front wheel angle at each point, from the circle through it and its
/// neighbours (Heron), the ends taking their neighbour's.
fn steering_angles(points: &[TrajectoryPoint], wheelbase: f64) -> Vec<f64> {
    let n = points.len();
    let mut angles = vec![0.0; n];
    if n < 3 {
        return angles;
    }
    for i in 1..n - 1 {
        let (a, b, c) = (points[i - 1], points[i], points[i + 1]);
        let ab = (b.x - a.x).hypot(b.y - a.y);
        let bc = (c.x - b.x).hypot(c.y - b.y);
        let ca = (a.x - c.x).hypot(a.y - c.y);
        let area2 = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
        let kappa = if ab * bc * ca < 1.0e-6 {
            0.0
        } else {
            2.0 * area2 / (ab * bc * ca)
        };
        let sign = if (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) < 0.0 {
            -1.0
        } else {
            1.0
        };
        angles[i] = (wheelbase * kappa * sign).atan();
    }
    angles[0] = angles[1];
    angles[n - 1] = angles[n - 2];
    angles
}

fn assert_within_bounds(points: &[TrajectoryPoint], config: &PlannerConfig) {
    assert!(
        (2..=MAX_TRAJECTORY_POINTS).contains(&points.len()),
        "{}",
        points.len()
    );
    let angles = steering_angles(points, config.wheelbase);
    for (p, angle) in points.iter().zip(&angles) {
        assert!(p.velocity >= -EPS, "negative speed {}", p.velocity);
        assert!(
            p.acceleration >= -config.deceleration - EPS && p.acceleration <= EPS,
            "acceleration {}",
            p.acceleration
        );
        let kappa = angle.tan() / config.wheelbase;
        assert!(
            p.velocity * p.velocity * kappa.abs() <= config.max_lateral_acceleration + EPS,
            "lateral acceleration {}",
            p.velocity * p.velocity * kappa.abs()
        );
    }
    for (w, a) in points.windows(2).zip(angles.windows(2)) {
        let dt = w[1].time_from_start - w[0].time_from_start;
        assert!(dt >= -EPS, "time runs back");
        assert!(w[1].velocity <= w[0].velocity + EPS, "speed rises");
        let da = (w[1].acceleration - w[0].acceleration).abs();
        let dd = (a[1] - a[0]).abs();
        if dt > EPS {
            assert!(da / dt <= config.jerk + EPS, "jerk {}", da / dt);
            assert!(
                dd / dt <= config.max_steering_rate + EPS,
                "steering rate {}",
                dd / dt
            );
        } else {
            assert!(da <= EPS && dd <= EPS, "a step at one instant");
        }
    }
}

const fn ms(ms: u64) -> Instant {
    Instant::from_nanos(ms * 1_000_000)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn never_emits_a_profile_outside_its_hard_bounds(scenario in scenario()) {
        let config = scenario.config;
        let path = path_of(&scenario);
        let mut node = MrmPlanner::new(config);
        let (mut s, mut speed, mut acceleration) = (5.0, scenario.speed, scenario.acceleration);
        let mut offset = scenario.offset;
        let mut previous: Option<TrajectoryPoint> = None;
        let mut refused = false;
        for (i, (active, ego_heard, drift)) in scenario.steps.iter().copied().enumerate() {
            let now = ms(STEP_MS * (i as u64 + 1));
            let mode = if i >= scenario.activate_at && active {
                Mode::MrmExecute
            } else {
                Mode::AdsActive
            };
            let (x, y, yaw) = along(&path, s);
            let ego = Ego {
                x: x - yaw.sin() * offset,
                y: y + yaw.cos() * offset,
                speed,
            };
            let input = PlannerInput {
                mode: Some(mode),
                path: Some((now, path)),
                ego: ego_heard.then_some((now, ego)),
                acceleration: Some((now, acceleration)),
            };
            let output = node.step(&input, now);

            match output.status {
                Status::Inactive => {
                    prop_assert_eq!(mode, Mode::AdsActive);
                    refused = false;
                    previous = None;
                }
                Status::Refused(_) => refused = true,
                Status::Operating | Status::Standstill => {
                    prop_assert!(!refused, "a refusal was lifted within the episode");
                }
            }
            prop_assert_eq!(
                output.trajectory.is_some(),
                matches!(output.status, Status::Operating | Status::Standstill)
            );
            prop_assert_eq!(output.gear.is_some(), output.trajectory.is_some());
            prop_assert_eq!(
                output.gear == Some(Gear::Park),
                output.status == Status::Standstill
            );

            if let Some(trajectory) = &output.trajectory {
                let points = trajectory.as_slice();
                assert_within_bounds(points, &config);
                let first = points[0];
                if let Some(before) = previous {
                    prop_assert!(first.velocity <= before.velocity + EPS, "the ramp rose");
                    prop_assert!(
                        (first.acceleration - before.acceleration).abs()
                            <= config.jerk * DT + EPS,
                        "the ramp jerked between steps"
                    );
                }
                previous = Some(first);
                let target = first.velocity;
                let accel = (target - speed) / DT;
                acceleration += (accel.clamp(-4.0, 2.0) - acceleration) * DT / scenario.lag;
            } else if mode == Mode::AdsActive {
                acceleration = scenario.acceleration;
            }
            speed = (speed + acceleration * DT).clamp(0.0, 20.0);
            s += speed * DT;
            offset = (offset + drift).clamp(-1.3, 1.3);
        }
    }
}
