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

//! `N4` `si_vehicle_state_estimator`: the island's own ego state (design V1.0
//! sections 6.1 and 8.1, WP0-WP3-SafetyFloor.md section 3).
//!
//! The node dead-reckons pose, twist and acceleration from the chassis
//! signals (A4 through `I16`) and the island IMU where fitted, and arbitrates
//! between that and the HPC's reference odometry (B9), as the message-flow
//! catalogue's note 7 draws it.
//!
//! - **Dead reckoning.** Speed is the chassis longitudinal velocity. The yaw
//!   rate and the longitudinal acceleration come from the IMU while it
//!   reports within its timeout, else from the chassis: the ESC yaw rate,
//!   and the derivative of the chassis speed. Without a chassis report
//!   within its timeout there is no ego state.
//! - **Covariance.** Each step adds the variance of its displacement and
//!   heading increment, from the noise of the sources in use, so a lost IMU
//!   widens the covariance at once (twist, acceleration) and over time
//!   (pose).
//! - **Arbitration.** While the reference reports within its timeout and
//!   agrees, the pose is the newest reference dead-reckoned to the step. On
//!   loss the node dead-reckons from the last reference alone, and takes the
//!   reference again when it returns.
//! - **Cross-check.** A second track is anchored to the reference once per
//!   check window and dead-reckoned with the ego state; at the end of the
//!   window the reference must lie within the position and yaw bounds of
//!   it. The reference speed must match the chassis speed within its bound,
//!   with a number of consecutive misses allowed. A failed check makes the
//!   node island-only for the drive cycle, from the check track, the last
//!   reference that passed: `ODOMETRY_DIVERGED` holds from
//!   then on and is raised on the step of the transition, to `N8`. A
//!   reference that walks slower than the position bound per check window
//!   passes every check: the window bounds how far the island's own drift
//!   can accumulate, and so sets the detection floor.

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;

use crate::StepNode;

/// The pose variance, m^2 and rad^2, before the first reference: the island
/// knows its motion but not where it is.
pub const UNANCHORED_VARIANCE: f64 = 1.0e6;

/// The standard deviation of each signal, the covariance model's inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noise {
    /// The chassis longitudinal velocity, m/s.
    pub speed: f64,
    /// The IMU yaw rate, rad/s.
    pub imu_yaw_rate: f64,
    /// The chassis (ESC) yaw rate, rad/s.
    pub chassis_yaw_rate: f64,
    /// The IMU longitudinal acceleration, m/s^2.
    pub imu_acceleration: f64,
    /// The derivative of the chassis speed, m/s^2.
    pub chassis_acceleration: f64,
}

/// The node's parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EstimatorConfig {
    /// Silence of the chassis reports after which there is no ego state.
    pub chassis_timeout: Duration,
    /// Silence of the IMU after which the chassis alone is used.
    pub imu_timeout: Duration,
    /// Silence of the reference after which it counts as lost.
    pub reference_timeout: Duration,
    /// The length of one pose cross-check.
    pub check_window: Duration,
    /// The largest distance, m, between the reference and the island's track
    /// at the end of a check window.
    pub max_position_error: f64,
    /// The largest yaw difference, rad, at the end of a check window.
    pub max_yaw_error: f64,
    /// The largest difference, m/s, between the reference and chassis speed.
    pub max_speed_error: f64,
    /// Consecutive references beyond the speed bound that make a divergence.
    pub speed_mismatch_count: u32,
    /// The signal noise.
    pub noise: Noise,
}

/// A planar pose in the reference's frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose2 {
    /// Position, m.
    pub x: f64,
    /// Position, m.
    pub y: f64,
    /// Heading, rad, in (-pi, pi].
    pub yaw: f64,
}

/// One chassis status (badge V: `VelocityReport`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChassisReport {
    /// Longitudinal velocity, m/s.
    pub speed: f64,
    /// The ESC yaw rate, rad/s.
    pub yaw_rate: f64,
}

/// One island IMU sample (A4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuSample {
    /// Yaw rate, rad/s.
    pub yaw_rate: f64,
    /// Longitudinal acceleration, m/s^2.
    pub acceleration: f64,
}

/// One HPC reference odometry (B9).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reference {
    /// The pose.
    pub pose: Pose2,
    /// Longitudinal velocity, m/s.
    pub speed: f64,
    /// The variance of x and of y, m^2.
    pub position_variance: f64,
    /// The variance of the yaw, rad^2.
    pub yaw_variance: f64,
}

/// What one step reads: the newest message of each input since the previous
/// step, with its arrival time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EstimatorInput {
    /// The chassis status.
    pub chassis: Option<(Instant, ChassisReport)>,
    /// The IMU.
    pub imu: Option<(Instant, ImuSample)>,
    /// The reference.
    pub reference: Option<(Instant, Reference)>,
}

/// Why the pose is the island's alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IslandOnly {
    /// No reference since boot.
    NoReference,
    /// The reference is silent beyond its timeout.
    ReferenceLost,
    /// The reference failed a cross-check (latched).
    Diverged,
}

/// Where the published pose comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PoseSource {
    /// The newest reference, dead-reckoned to the step.
    Reference,
    /// The island's dead reckoning alone.
    Island(IslandOnly),
}

/// Where the yaw rate and acceleration come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionSource {
    /// The island IMU.
    Imu,
    /// The chassis alone.
    Chassis,
}

/// The ego state of one step (badge E).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EgoState {
    /// The pose.
    pub pose: Pose2,
    /// Longitudinal velocity, m/s.
    pub speed: f64,
    /// Yaw rate, rad/s.
    pub yaw_rate: f64,
    /// Longitudinal acceleration, m/s^2.
    pub acceleration: f64,
    /// The variance of x and of y, m^2.
    pub position_variance: f64,
    /// The variance of the yaw, rad^2.
    pub yaw_variance: f64,
    /// The variance of the speed, (m/s)^2.
    pub speed_variance: f64,
    /// The variance of the yaw rate, (rad/s)^2.
    pub yaw_rate_variance: f64,
    /// The variance of the acceleration, (m/s^2)^2.
    pub acceleration_variance: f64,
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EstimatorOutput {
    /// The ego state; `None` without a chassis report within its timeout.
    pub ego: Option<EgoState>,
    /// Where the pose comes from.
    pub pose_source: PoseSource,
    /// Where the yaw rate and acceleration come from.
    pub motion_source: MotionSource,
    /// `ODOMETRY_DIVERGED` from the divergence on.
    pub fault: Option<FaultCode>,
    /// `ODOMETRY_DIVERGED` on the step of the transition only.
    pub raised: Option<FaultCode>,
}

/// A dead-reckoned pose and its variance.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Track {
    pose: Pose2,
    position_variance: f64,
    yaw_variance: f64,
}

impl Track {
    const fn anchored(reference: &Reference) -> Self {
        Self {
            pose: reference.pose,
            position_variance: reference.position_variance,
            yaw_variance: reference.yaw_variance,
        }
    }

    /// Advance by `dt` seconds at `speed` and `yaw_rate`, the heading taken
    /// at the middle of the interval.
    fn advance(&mut self, dt: f64, speed: f64, yaw_rate: f64, speed_sd: f64, yaw_rate_sd: f64) {
        let mid_yaw = self.pose.yaw + 0.5 * yaw_rate * dt;
        let distance = speed * dt;
        self.pose.x += distance * libm::cos(mid_yaw);
        self.pose.y += distance * libm::sin(mid_yaw);
        self.pose.yaw = wrap(self.pose.yaw + yaw_rate * dt);
        let along = speed_sd * dt;
        self.position_variance += along * along + distance * distance * self.yaw_variance;
        let turn = yaw_rate_sd * dt;
        self.yaw_variance += turn * turn;
    }
}

/// The heading of a quaternion `(x, y, z, w)`, rad.
#[must_use]
pub fn yaw_of_quaternion(x: f64, y: f64, z: f64, w: f64) -> f64 {
    libm::atan2(2.0 * (w * z + x * y), 1.0 - 2.0 * (y * y + z * z))
}

/// The `(z, w)` of the quaternion of a heading about the vertical axis.
#[must_use]
pub fn quaternion_of_yaw(yaw: f64) -> (f64, f64) {
    (libm::sin(0.5 * yaw), libm::cos(0.5 * yaw))
}

/// `angle` in (-pi, pi].
fn wrap(angle: f64) -> f64 {
    use core::f64::consts::{PI, TAU};
    let wrapped = angle - TAU * libm::floor((angle + PI) / TAU);
    if wrapped <= -PI {
        wrapped + TAU
    } else {
        wrapped
    }
}

fn within(now: Instant, at: Option<Instant>, timeout: Duration) -> bool {
    at.is_some_and(|at| u128::from(now.checked_nanos_since(at).unwrap_or(0)) < timeout.as_nanos())
}

#[allow(clippy::cast_precision_loss)]
fn seconds_between(later: Instant, earlier: Instant) -> f64 {
    later.checked_nanos_since(earlier).unwrap_or(0) as f64 * 1.0e-9
}

/// The `N4` logic.
#[derive(Clone, Debug)]
pub struct VehicleStateEstimator {
    config: EstimatorConfig,
    last_step: Option<Instant>,
    chassis: Option<(Instant, ChassisReport)>,
    chassis_acceleration: f64,
    imu: Option<(Instant, ImuSample)>,
    reference_at: Option<Instant>,
    ego: Track,
    check: Option<(Instant, Track)>,
    speed_misses: u32,
    pose_source: PoseSource,
}

impl VehicleStateEstimator {
    /// The node at boot.
    #[must_use]
    pub const fn new(config: EstimatorConfig) -> Self {
        Self {
            config,
            last_step: None,
            chassis: None,
            chassis_acceleration: 0.0,
            imu: None,
            reference_at: None,
            ego: Track {
                pose: Pose2 {
                    x: 0.0,
                    y: 0.0,
                    yaw: 0.0,
                },
                position_variance: UNANCHORED_VARIANCE,
                yaw_variance: UNANCHORED_VARIANCE,
            },
            check: None,
            speed_misses: 0,
            pose_source: PoseSource::Island(IslandOnly::NoReference),
        }
    }

    /// Where the pose came from after the last step.
    #[must_use]
    pub const fn pose_source(&self) -> PoseSource {
        self.pose_source
    }

    const fn diverged(&self) -> bool {
        matches!(self.pose_source, PoseSource::Island(IslandOnly::Diverged))
    }

    fn take_chassis(&mut self, at: Instant, report: ChassisReport) {
        if let Some((previous_at, previous)) = self.chassis {
            let dt = seconds_between(at, previous_at);
            if dt > 0.0 {
                self.chassis_acceleration = (report.speed - previous.speed) / dt;
            }
        }
        self.chassis = Some((at, report));
    }

    /// Cross-check a new reference and choose the pose source.
    fn arbitrate(
        &mut self,
        reference_input: Option<(Instant, Reference)>,
        now: Instant,
        speed: f64,
        yaw_rate: f64,
        yaw_rate_sd: f64,
    ) {
        if let Some((at, reference)) = reference_input {
            let returning = !within(now, self.reference_at, self.config.reference_timeout);
            if returning {
                self.check = None;
                self.speed_misses = 0;
            }
            self.reference_at = Some(at);
            if self.cross_check(at, &reference, speed) {
                self.pose_source = PoseSource::Island(IslandOnly::Diverged);
                if let Some((_, track)) = self.check.take() {
                    self.ego = track;
                }
            } else {
                let mut anchored = Track::anchored(&reference);
                anchored.advance(
                    seconds_between(now, at),
                    speed,
                    yaw_rate,
                    self.config.noise.speed,
                    yaw_rate_sd,
                );
                self.ego = anchored;
            }
        }
        if !self.diverged() {
            self.pose_source = if within(now, self.reference_at, self.config.reference_timeout) {
                PoseSource::Reference
            } else if self.reference_at.is_some() {
                PoseSource::Island(IslandOnly::ReferenceLost)
            } else {
                PoseSource::Island(IslandOnly::NoReference)
            };
        }
    }

    /// Cross-check one reference; true when it diverges.
    fn cross_check(&mut self, at: Instant, reference: &Reference, chassis_speed: f64) -> bool {
        let config = self.config;
        if libm::fabs(reference.speed - chassis_speed) > config.max_speed_error {
            self.speed_misses = self.speed_misses.saturating_add(1);
        } else {
            self.speed_misses = 0;
        }
        if self.speed_misses >= config.speed_mismatch_count.max(1) {
            return true;
        }
        match self.check {
            Some((started, track))
                if u128::from(at.checked_nanos_since(started).unwrap_or(0))
                    >= config.check_window.as_nanos() =>
            {
                let dx = reference.pose.x - track.pose.x;
                let dy = reference.pose.y - track.pose.y;
                let position_error = libm::sqrt(dx * dx + dy * dy);
                let yaw_error = libm::fabs(wrap(reference.pose.yaw - track.pose.yaw));
                if position_error > config.max_position_error || yaw_error > config.max_yaw_error {
                    return true;
                }
                self.check = Some((at, Track::anchored(reference)));
            }
            Some(_) => {}
            None => self.check = Some((at, Track::anchored(reference))),
        }
        false
    }
}

impl StepNode for VehicleStateEstimator {
    type Input = EstimatorInput;
    type Output = EstimatorOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        let config = self.config;
        if let Some((at, report)) = input.chassis {
            self.take_chassis(at, report);
        }
        if input.imu.is_some() {
            self.imu = input.imu;
        }
        let dt = self
            .last_step
            .map_or(0.0, |last| seconds_between(now, last));
        self.last_step = Some(now);

        let imu = self
            .imu
            .filter(|(at, _)| within(now, Some(*at), config.imu_timeout))
            .map(|(_, sample)| sample);
        let motion_source = if imu.is_some() {
            MotionSource::Imu
        } else {
            MotionSource::Chassis
        };
        let chassis = self
            .chassis
            .filter(|(at, _)| within(now, Some(*at), config.chassis_timeout))
            .map(|(_, report)| report);

        let was_diverged = self.diverged();
        let Some(chassis) = chassis else {
            return EstimatorOutput {
                ego: None,
                pose_source: self.pose_source,
                motion_source,
                fault: was_diverged.then_some(FaultCode::OdometryDiverged),
                raised: None,
            };
        };

        let noise = config.noise;
        let (yaw_rate, yaw_rate_sd, acceleration, acceleration_sd) = match imu {
            Some(sample) => (
                sample.yaw_rate,
                noise.imu_yaw_rate,
                sample.acceleration,
                noise.imu_acceleration,
            ),
            None => (
                chassis.yaw_rate,
                noise.chassis_yaw_rate,
                self.chassis_acceleration,
                noise.chassis_acceleration,
            ),
        };

        self.ego
            .advance(dt, chassis.speed, yaw_rate, noise.speed, yaw_rate_sd);
        if let Some((_, track)) = &mut self.check {
            track.advance(dt, chassis.speed, yaw_rate, noise.speed, yaw_rate_sd);
        }

        if !was_diverged {
            self.arbitrate(input.reference, now, chassis.speed, yaw_rate, yaw_rate_sd);
        }

        let diverged = self.diverged();
        EstimatorOutput {
            ego: Some(EgoState {
                pose: self.ego.pose,
                speed: chassis.speed,
                yaw_rate,
                acceleration,
                position_variance: self.ego.position_variance,
                yaw_variance: self.ego.yaw_variance,
                speed_variance: noise.speed * noise.speed,
                yaw_rate_variance: yaw_rate_sd * yaw_rate_sd,
                acceleration_variance: acceleration_sd * acceleration_sd,
            }),
            pose_source: self.pose_source,
            motion_source,
            fault: diverged.then_some(FaultCode::OdometryDiverged),
            raised: (diverged && !was_diverged).then_some(FaultCode::OdometryDiverged),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::vec::Vec;
    use core::f64::consts::PI;
    use core::time::Duration;

    use si_core::FaultCode;
    use si_hal::Instant;

    use super::{
        ChassisReport, EstimatorConfig, EstimatorInput, EstimatorOutput, ImuSample, IslandOnly,
        MotionSource, Noise, Pose2, PoseSource, Reference, UNANCHORED_VARIANCE,
        VehicleStateEstimator, wrap,
    };
    use crate::StepNode;

    const STEP_MS: u64 = 10;
    const STEP_S: f64 = 0.01;

    /// B4 from the B2 road-class bound of a highway (design V1.0 section
    /// 3.1, 60 km/h) at the provisional `a_emg` of `I6`, 2.5 m/s^2: 55.6 m.
    const B4_SPEED: f64 = 60.0 / 3.6;
    const A_EMG: f64 = 2.5;

    fn config() -> EstimatorConfig {
        EstimatorConfig {
            chassis_timeout: Duration::from_millis(50),
            imu_timeout: Duration::from_millis(50),
            reference_timeout: Duration::from_millis(100),
            check_window: Duration::from_millis(1000),
            max_position_error: 1.0,
            max_yaw_error: 0.1,
            max_speed_error: 1.0,
            speed_mismatch_count: 5,
            noise: Noise {
                speed: 0.1,
                imu_yaw_rate: 0.005,
                chassis_yaw_rate: 0.02,
                imu_acceleration: 0.1,
                chassis_acceleration: 0.5,
            },
        }
    }

    fn ms(millis: u64) -> Instant {
        Instant::from_nanos(millis * 1_000_000)
    }

    /// A vehicle driven by the test: the truth the estimator is scored on.
    #[derive(Clone, Copy)]
    struct Truth {
        pose: Pose2,
        speed: f64,
        yaw_rate: f64,
        acceleration: f64,
    }

    impl Truth {
        const fn at_speed(speed: f64, yaw_rate: f64) -> Self {
            Self {
                pose: Pose2 {
                    x: 100.0,
                    y: -50.0,
                    yaw: 0.3,
                },
                speed,
                yaw_rate,
                acceleration: 0.0,
            }
        }

        /// Advance one step in 100 sub-steps.
        fn advance(&mut self) {
            let dt = STEP_S / 100.0;
            for _ in 0..100 {
                let speed = (self.speed + self.acceleration * dt).max(0.0);
                let distance = f64::midpoint(self.speed, speed) * dt;
                let mid_yaw = self.pose.yaw + 0.5 * self.yaw_rate * dt;
                self.pose.x += distance * libm::cos(mid_yaw);
                self.pose.y += distance * libm::sin(mid_yaw);
                self.pose.yaw = wrap(self.pose.yaw + self.yaw_rate * dt);
                self.speed = speed;
            }
        }

        const fn chassis(&self) -> ChassisReport {
            ChassisReport {
                speed: self.speed,
                yaw_rate: self.yaw_rate,
            }
        }

        const fn imu(&self) -> ImuSample {
            ImuSample {
                yaw_rate: self.yaw_rate,
                acceleration: self.acceleration,
            }
        }

        const fn reference(&self) -> Reference {
            Reference {
                pose: self.pose,
                speed: self.speed,
                position_variance: 0.01,
                yaw_variance: 0.0001,
            }
        }
    }

    struct Run {
        node: VehicleStateEstimator,
        truth: Truth,
        now_ms: u64,
    }

    impl Run {
        fn new(truth: Truth) -> Self {
            Self {
                node: VehicleStateEstimator::new(config()),
                truth,
                now_ms: 0,
            }
        }

        /// One step: the truth moves, then the inputs `make` chooses arrive.
        fn step(&mut self, make: impl Fn(&Truth, Instant) -> EstimatorInput) -> EstimatorOutput {
            self.now_ms += STEP_MS;
            self.truth.advance();
            let now = ms(self.now_ms);
            let input = make(&self.truth, now);
            self.node.step(&input, now)
        }
    }

    /// Chassis and IMU every step, the reference every other step (B9 is
    /// 50 Hz).
    fn all(truth: &Truth, now: Instant) -> EstimatorInput {
        let reference = (now.as_nanos() / 1_000_000 % 20 == 0).then(|| (now, truth.reference()));
        EstimatorInput {
            chassis: Some((now, truth.chassis())),
            imu: Some((now, truth.imu())),
            reference,
        }
    }

    fn no_reference(truth: &Truth, now: Instant) -> EstimatorInput {
        EstimatorInput {
            reference: None,
            ..all(truth, now)
        }
    }

    fn chassis_only(truth: &Truth, now: Instant) -> EstimatorInput {
        EstimatorInput {
            chassis: Some((now, truth.chassis())),
            imu: None,
            reference: None,
        }
    }

    fn distance(a: Pose2, b: Pose2) -> f64 {
        libm::sqrt((a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y))
    }

    /// Anchor on the reference, lose it, and brake to a stop on a curve:
    /// returns the largest position error over the stop.
    fn drift_over_a_b4_stop(make: fn(&Truth, Instant) -> EstimatorInput) -> f64 {
        let mut run = Run::new(Truth::at_speed(B4_SPEED, 0.05));
        for _ in 0..20 {
            run.step(all);
        }
        run.truth.acceleration = -A_EMG;
        let mut worst: f64 = 0.0;
        let mut travelled = 0.0;
        let start = run.truth.pose;
        while run.truth.speed > 0.0 {
            let output = run.step(make);
            let ego = output.ego.expect("an ego state");
            worst = worst.max(distance(ego.pose, run.truth.pose));
            travelled = distance(start, run.truth.pose);
        }
        assert!(travelled > 50.0, "the stop covered {travelled} m");
        worst
    }

    #[test]
    fn drift_over_the_b4_stopping_distance() {
        let with_imu = drift_over_a_b4_stop(no_reference);
        assert!(with_imu < 0.1, "IMU and chassis: {with_imu} m");
        let chassis = drift_over_a_b4_stop(chassis_only);
        assert!(chassis < 0.1, "chassis alone: {chassis} m");
    }

    #[test]
    fn imu_loss_falls_back_to_the_chassis_with_a_wider_covariance() {
        let mut run = Run::new(Truth::at_speed(10.0, 0.02));
        let mut with_imu = None;
        for _ in 0..100 {
            with_imu = run.step(no_reference).ego;
        }
        let with_imu = with_imu.expect("an ego state");
        let output = run.step(no_reference);
        assert_eq!(output.motion_source, MotionSource::Imu);
        let mut output = output;
        for _ in 0..6 {
            output = run.step(chassis_only);
        }
        assert_eq!(output.motion_source, MotionSource::Chassis);
        let chassis = output.ego.expect("an ego state");
        assert!(chassis.yaw_rate_variance > with_imu.yaw_rate_variance);
        assert!(chassis.acceleration_variance > with_imu.acceleration_variance);

        let grow = |make: fn(&Truth, Instant) -> EstimatorInput| {
            let mut run = Run::new(Truth::at_speed(10.0, 0.02));
            for _ in 0..20 {
                run.step(all);
            }
            let before = run.step(make).ego.expect("an ego state").yaw_variance;
            let mut after = before;
            for _ in 0..500 {
                after = run.step(make).ego.expect("an ego state").yaw_variance;
            }
            after - before
        };
        assert!(grow(chassis_only) > grow(no_reference));
        assert_eq!(output.fault, None);
    }

    #[test]
    fn an_agreeing_reference_is_the_pose() {
        let mut run = Run::new(Truth::at_speed(10.0, 0.05));
        let output = run.step(no_reference);
        assert_eq!(
            output.pose_source,
            PoseSource::Island(IslandOnly::NoReference)
        );
        let ego = output.ego.expect("an ego state");
        assert!((ego.position_variance - UNANCHORED_VARIANCE).abs() < 1.0);
        for _ in 0..1000 {
            let output = run.step(all);
            assert_eq!(output.pose_source, PoseSource::Reference);
            assert_eq!(output.fault, None);
            let ego = output.ego.expect("an ego state");
            assert!(distance(ego.pose, run.truth.pose) < 0.01);
            assert!(ego.position_variance < 0.1);
        }
    }

    #[test]
    fn a_drifting_reference_diverges_once_and_the_island_keeps_its_own_pose() {
        let (raised, at) = walk(1.5);
        assert_eq!(raised, [FaultCode::OdometryDiverged]);
        // 1 m at 1.5 m/s, checked at the end of a 1 s window.
        let at = at.expect("a divergence");
        assert!(at <= 2_000, "diverged after {at} ms");
    }

    #[test]
    fn a_walk_below_the_bound_per_window_is_the_detection_floor() {
        assert_eq!(walk(0.5), (Vec::new(), None));
    }

    /// The HPC's position walks sideways at `rate` m/s, its speed right.
    fn walk(rate: f64) -> (Vec<FaultCode>, Option<u64>) {
        let mut run = Run::new(Truth::at_speed(10.0, 0.0));
        for _ in 0..100 {
            run.step(all);
        }
        let start = run.now_ms;
        let mut raised = Vec::new();
        let mut diverged_at = None;
        let mut error_at_divergence = 0.0;
        for _ in 0..500 {
            let output = run.step(|truth, now| {
                let mut input = all(truth, now);
                if let Some((_, reference)) = &mut input.reference {
                    let walked = f64::from(
                        u32::try_from(now.as_nanos() / 1_000_000 - start).unwrap_or(u32::MAX),
                    ) * 1.0e-3
                        * rate;
                    reference.pose.y += walked;
                }
                input
            });
            let error = distance(output.ego.expect("an ego state").pose, run.truth.pose);
            if let Some(code) = output.raised {
                raised.push(code);
                diverged_at = Some(run.now_ms - start);
                error_at_divergence = error;
            }
            if diverged_at.is_some() {
                assert_eq!(output.pose_source, PoseSource::Island(IslandOnly::Diverged));
                assert_eq!(output.fault, Some(FaultCode::OdometryDiverged));
                // The island no longer follows the walk.
                assert!(error - error_at_divergence < 0.01, "{error} m");
            }
        }
        (raised, diverged_at)
    }

    #[test]
    fn a_reference_jump_diverges_at_the_end_of_the_window() {
        let mut run = Run::new(Truth::at_speed(5.0, 0.0));
        for _ in 0..50 {
            run.step(all);
        }
        let mut raised = 0;
        for _ in 0..150 {
            let output = run.step(|truth, now| {
                let mut input = all(truth, now);
                if let Some((_, reference)) = &mut input.reference {
                    reference.pose.yaw = wrap(reference.pose.yaw + PI / 4.0);
                }
                input
            });
            raised += usize::from(output.raised.is_some());
        }
        assert_eq!(raised, 1);
    }

    #[test]
    fn a_wrong_reference_speed_diverges_after_the_allowed_misses() {
        let mut run = Run::new(Truth::at_speed(10.0, 0.0));
        for _ in 0..20 {
            run.step(all);
        }
        let wrong = |truth: &Truth, now: Instant| {
            let mut input = all(truth, now);
            if let Some((_, reference)) = &mut input.reference {
                reference.speed += 2.0;
            }
            input
        };
        // Four misses (references every other step) are allowed.
        for _ in 0..8 {
            assert_eq!(run.step(wrong).raised, None);
        }
        // A good reference resets the count.
        run.step(all);
        run.step(all);
        for _ in 0..8 {
            assert_eq!(run.step(wrong).raised, None);
        }
        run.step(wrong);
        assert_eq!(run.step(wrong).raised, Some(FaultCode::OdometryDiverged));
    }

    #[test]
    fn a_lost_reference_is_not_a_fault_and_is_taken_again() {
        let mut run = Run::new(Truth::at_speed(10.0, 0.05));
        for _ in 0..50 {
            run.step(all);
        }
        let mut output = run.step(no_reference);
        for _ in 0..20 {
            output = run.step(no_reference);
        }
        assert_eq!(
            output.pose_source,
            PoseSource::Island(IslandOnly::ReferenceLost)
        );
        assert_eq!(output.fault, None);
        for _ in 0..2 {
            output = run.step(all);
        }
        assert_eq!(output.pose_source, PoseSource::Reference);
        assert_eq!(output.fault, None);
    }

    #[test]
    fn no_chassis_no_ego_state() {
        let mut run = Run::new(Truth::at_speed(10.0, 0.0));
        run.step(all);
        let mut output = run.step(all);
        assert!(output.ego.is_some());
        for _ in 0..6 {
            output = run.step(|truth, now| EstimatorInput {
                chassis: None,
                ..all(truth, now)
            });
        }
        assert_eq!(output.ego, None);
    }

    #[test]
    fn quaternions_round_trip() {
        for yaw in [-3.0, -1.0, 0.0, 0.5, 3.1] {
            let (z, w) = super::quaternion_of_yaw(yaw);
            assert!(libm::fabs(super::yaw_of_quaternion(0.0, 0.0, z, w) - yaw) < 1e-12);
        }
    }

    #[test]
    fn wrap_stays_in_the_half_open_interval() {
        for angle in [-7.0, -PI, -1.0, 0.0, 1.0, PI, 7.0, 100.0] {
            let wrapped = wrap(angle);
            assert!(wrapped > -PI && wrapped <= PI, "{angle} -> {wrapped}");
            assert!(libm::fabs(libm::sin(wrapped) - libm::sin(angle)) < 1e-9);
        }
    }
}
