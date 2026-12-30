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

//! `N9` `si_actuator_supervisor`: the actuators against the command (design
//! V1.0 sections 6.1 and 8.3, WP0-WP3-SafetyFloor.md section 3).
//!
//! The node compares what `I1` commands (F6) with what `I16` reports the
//! vehicle achieved (F5), and reports `ACTUATOR_NOT_TRACKING` to `N8` (D22),
//! which enters B4 on it (section 3.1).
//!
//! - **Engagement.** An axis is supervised while the vehicle's control mode
//!   lets the island drive it: steering in `AUTONOMOUS` and
//!   `AUTONOMOUS_STEER_ONLY`, the longitudinal axis in `AUTONOMOUS` and
//!   `AUTONOMOUS_VELOCITY_ONLY`. `MANUAL` is the driver's override and ends
//!   supervision without a fault; nothing is supervised before the first
//!   autonomous mode.
//! - **Availability.** An axis the island drove that the control mode drops
//!   for anything but `MANUAL` (steering: the EPS; longitudinal: drive and
//!   brake) for longer than the debounce is lost.
//! - **Feedback.** While an axis is driven its feedback must keep arriving:
//!   the steering report for steering, the velocity and actuation reports
//!   for the longitudinal axis. Silence beyond the timeout is non-response.
//! - **Tracking.** With a command within its timeout, the steering angle is
//!   compared with the commanded tire angle, and the acceleration, the
//!   derivative of the reported speed over a window, with the commanded
//!   acceleration. An error beyond the axis's tolerance opens an excursion:
//!   unless the achieved value has moved toward the command by the minimum
//!   progress within the response time, the actuator did not respond; an
//!   excursion that outlasts the settle time is a mismatch. A vehicle at
//!   standstill under a command that does not accelerate tracks.
//! - **Brake.** While a deceleration of at least the brake demand is
//!   commanded and the vehicle moves, the brake report must reach its
//!   minimum within the brake response time and stay there.
//! - **Latching.** The first cause holds for the drive cycle and
//!   `ACTUATOR_NOT_TRACKING` is raised once, on the step it is found. The
//!   escalation of a non-response during B4 to the gate's built-in stop and
//!   the FSI line (section 5.3, step 3c) is outside the node graph.

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;

use crate::StepNode;

/// The speed reports kept for the acceleration: the window at 100 Hz with
/// room to spare.
pub const SPEED_SAMPLES: usize = 64;

/// An axis of the vehicle the island drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// The steering tire angle, through the EPS.
    Steering,
    /// Drive and brake.
    Longitudinal,
}

impl Axis {
    /// Both axes, in the order they are checked.
    pub const ALL: [Self; 2] = [Self::Steering, Self::Longitudinal];

    const fn index(self) -> usize {
        match self {
            Self::Steering => 0,
            Self::Longitudinal => 1,
        }
    }
}

/// A feedback signal of `I16` (F5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feedback {
    /// `VelocityReport`.
    Velocity,
    /// `SteeringReport`.
    Steering,
    /// `ActuationReportStamped`, the brake report.
    Actuation,
}

/// Why the actuators are not tracking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cause {
    /// A feedback signal of a driven axis fell silent.
    FeedbackLost(Feedback),
    /// The control mode dropped an axis the island drove.
    AvailabilityLost(Axis),
    /// The brake report stayed below its minimum under a braking demand.
    BrakeLost,
    /// The achieved value did not move toward the command in time.
    NoResponse(Axis),
    /// The error stayed beyond the tolerance past the settle time.
    Mismatch(Axis),
}

impl Cause {
    /// The cause as a log line names it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::FeedbackLost(Feedback::Velocity) => "velocity report lost",
            Self::FeedbackLost(Feedback::Steering) => "steering report lost",
            Self::FeedbackLost(Feedback::Actuation) => "actuation report lost",
            Self::AvailabilityLost(Axis::Steering) => "steering (EPS) availability lost",
            Self::AvailabilityLost(Axis::Longitudinal) => "longitudinal availability lost",
            Self::BrakeLost => "brake report below its minimum under braking",
            Self::NoResponse(Axis::Steering) => "steering did not respond",
            Self::NoResponse(Axis::Longitudinal) => "acceleration did not respond",
            Self::Mismatch(Axis::Steering) => "steering beyond tolerance",
            Self::Mismatch(Axis::Longitudinal) => "acceleration beyond tolerance",
        }
    }
}

/// `ControlModeReport.mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ControlMode {
    /// `NO_COMMAND`.
    NoCommand,
    /// `AUTONOMOUS`.
    Autonomous,
    /// `AUTONOMOUS_STEER_ONLY`.
    AutonomousSteerOnly,
    /// `AUTONOMOUS_VELOCITY_ONLY`.
    AutonomousVelocityOnly,
    /// `MANUAL`: the driver's override.
    Manual,
    /// `DISENGAGED`.
    Disengaged,
    /// `NOT_READY`, and any value the message does not define.
    NotReady,
}

impl ControlMode {
    /// The mode of a `ControlModeReport.mode` value.
    #[must_use]
    pub const fn from_wire(mode: u8) -> Self {
        match mode {
            0 => Self::NoCommand,
            1 => Self::Autonomous,
            2 => Self::AutonomousSteerOnly,
            3 => Self::AutonomousVelocityOnly,
            4 => Self::Manual,
            5 => Self::Disengaged,
            _ => Self::NotReady,
        }
    }

    /// True when the island drives `axis` in this mode.
    #[must_use]
    pub const fn drives(self, axis: Axis) -> bool {
        matches!(
            (self, axis),
            (Self::Autonomous, _)
                | (Self::AutonomousSteerOnly, Axis::Steering)
                | (Self::AutonomousVelocityOnly, Axis::Longitudinal)
        )
    }
}

/// The tracking bounds of one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisLimits {
    /// The largest error that tracks: rad for steering, m/s^2 for the
    /// acceleration.
    pub tolerance: f64,
    /// The time the achieved value has to move toward the command.
    pub response_time: Duration,
    /// How far it must move, in the axis's unit.
    pub min_progress: f64,
    /// The longest an error may stay beyond the tolerance.
    pub settle_time: Duration,
}

/// The node's parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SupervisorConfig {
    /// Silence of a driven axis's feedback that is non-response.
    pub feedback_timeout: Duration,
    /// Age of the newest command beyond which nothing is compared.
    pub command_timeout: Duration,
    /// How long a dropped axis may stay dropped.
    pub availability_debounce: Duration,
    /// Steering.
    pub steering: AxisLimits,
    /// Longitudinal acceleration.
    pub acceleration: AxisLimits,
    /// The window the achieved acceleration is differentiated over.
    pub acceleration_window: Duration,
    /// The speed, m/s, at or below which the vehicle stands.
    pub standstill_speed: f64,
    /// The commanded deceleration, m/s^2 and positive, from which the brake
    /// must act.
    pub brake_demand: f64,
    /// The least brake report under that demand (Autoware's unit, the
    /// vehicle's own scale).
    pub brake_report_min: f64,
    /// The time the brake report has to reach its minimum.
    pub brake_response_time: Duration,
}

/// The command of `I1` (F6), as far as `N9` reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Command {
    /// The steering tire angle, rad.
    pub steering: f64,
    /// The longitudinal acceleration, m/s^2.
    pub acceleration: f64,
}

/// What one step reads: the newest message of each input since the previous
/// step, with its arrival time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SupervisorInput {
    /// The command of `I1`.
    pub commanded: Option<(Instant, Command)>,
    /// `VelocityReport.longitudinal_velocity`, m/s.
    pub speed: Option<(Instant, f64)>,
    /// `SteeringReport.steering_tire_angle`, rad.
    pub steering: Option<(Instant, f64)>,
    /// `ActuationReport.brake_report`.
    pub brake: Option<(Instant, f64)>,
    /// `ControlModeReport.mode`.
    pub control_mode: Option<ControlMode>,
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupervisorOutput {
    /// The first cause found, held for the drive cycle.
    pub cause: Option<Cause>,
    /// `ACTUATOR_NOT_TRACKING` on the step the cause is found only.
    pub raised: Option<FaultCode>,
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

fn elapsed(now: Instant, since: Instant) -> u64 {
    now.checked_nanos_since(since).unwrap_or(0)
}

#[allow(clippy::cast_precision_loss)]
fn seconds_between(later: Instant, earlier: Instant) -> f64 {
    elapsed(later, earlier) as f64 * 1.0e-9
}

fn within(now: Instant, at: Option<Instant>, timeout: Duration) -> bool {
    at.is_some_and(|at| elapsed(now, at) < nanos(timeout))
}

/// True when a signal last heard at `last` is silent beyond `timeout`, its
/// silence counted from `since` at the earliest.
fn silent(now: Instant, last: Option<Instant>, since: Instant, timeout: Duration) -> bool {
    let reference = last.map_or(since, |last| last.max(since));
    elapsed(now, reference) >= nanos(timeout)
}

/// The newest speed reports, oldest first.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SpeedHistory {
    samples: [(Instant, f64); SPEED_SAMPLES],
    start: usize,
    len: usize,
}

impl SpeedHistory {
    const fn new() -> Self {
        Self {
            samples: [(Instant::from_nanos(0), 0.0); SPEED_SAMPLES],
            start: 0,
            len: 0,
        }
    }

    const fn at(&self, i: usize) -> (Instant, f64) {
        self.samples[(self.start + i) % SPEED_SAMPLES]
    }

    fn push(&mut self, at: Instant, speed: f64) {
        if self.len == SPEED_SAMPLES {
            self.start = (self.start + 1) % SPEED_SAMPLES;
            self.len -= 1;
        }
        self.samples[(self.start + self.len) % SPEED_SAMPLES] = (at, speed);
        self.len += 1;
    }

    /// The mean acceleration, m/s^2, over the newest `window` of reports;
    /// `None` until they span half of it.
    fn acceleration(&mut self, window: Duration) -> Option<f64> {
        let newest = self.at(self.len.checked_sub(1)?);
        while self.len > 1 && elapsed(newest.0, self.at(0).0) > nanos(window) {
            self.start = (self.start + 1) % SPEED_SAMPLES;
            self.len -= 1;
        }
        let oldest = self.at(0);
        let span = seconds_between(newest.0, oldest.0);
        let half = window.as_secs_f64() * 0.5;
        (span > 0.0 && span >= half).then(|| (newest.1 - oldest.1) / span)
    }
}

/// An error beyond the tolerance, from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Excursion {
    since: Instant,
    start: f64,
    positive: bool,
    responded: bool,
}

/// The tracking check of one axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Tracker {
    excursion: Option<Excursion>,
}

impl Tracker {
    fn check(
        &mut self,
        limits: &AxisLimits,
        commanded: f64,
        achieved: f64,
        now: Instant,
        axis: Axis,
    ) -> Option<Cause> {
        let error = commanded - achieved;
        if libm::fabs(error) <= limits.tolerance {
            self.excursion = None;
            return None;
        }
        let positive = error > 0.0;
        let excursion = match &mut self.excursion {
            Some(excursion) if excursion.positive == positive => excursion,
            other => other.insert(Excursion {
                since: now,
                start: achieved,
                positive,
                responded: false,
            }),
        };
        let progress = if positive {
            achieved - excursion.start
        } else {
            excursion.start - achieved
        };
        if progress >= limits.min_progress {
            excursion.responded = true;
        }
        let open = elapsed(now, excursion.since);
        if open >= nanos(limits.response_time) && !excursion.responded {
            return Some(Cause::NoResponse(axis));
        }
        (open >= nanos(limits.settle_time)).then_some(Cause::Mismatch(axis))
    }

    const fn reset(&mut self) {
        self.excursion = None;
    }
}

/// Whether the island drives an axis, and since when it was dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Engagement {
    armed_since: Option<Instant>,
    dropped_since: Option<Instant>,
}

/// The `N9` logic.
#[derive(Clone, Debug)]
pub struct ActuatorSupervisor {
    config: SupervisorConfig,
    commanded: Option<(Instant, Command)>,
    speed: Option<(Instant, f64)>,
    steering: Option<(Instant, f64)>,
    brake: Option<(Instant, f64)>,
    mode: Option<ControlMode>,
    history: SpeedHistory,
    engagement: [Engagement; 2],
    trackers: [Tracker; 2],
    brake_short_since: Option<Instant>,
    cause: Option<Cause>,
}

impl ActuatorSupervisor {
    /// The node at boot.
    #[must_use]
    pub const fn new(config: SupervisorConfig) -> Self {
        Self {
            config,
            commanded: None,
            speed: None,
            steering: None,
            brake: None,
            mode: None,
            history: SpeedHistory::new(),
            engagement: [Engagement {
                armed_since: None,
                dropped_since: None,
            }; 2],
            trackers: [Tracker { excursion: None }; 2],
            brake_short_since: None,
            cause: None,
        }
    }

    /// The cause found so far.
    #[must_use]
    pub const fn cause(&self) -> Option<Cause> {
        self.cause
    }

    fn take(&mut self, input: &SupervisorInput) {
        if input.commanded.is_some() {
            self.commanded = input.commanded;
        }
        if let Some((at, speed)) = input.speed {
            self.speed = Some((at, speed));
            self.history.push(at, speed);
        }
        if input.steering.is_some() {
            self.steering = input.steering;
        }
        if input.brake.is_some() {
            self.brake = input.brake;
        }
        if input.control_mode.is_some() {
            self.mode = input.control_mode;
        }
    }

    /// The axes the island drives now, and an axis dropped past the
    /// debounce.
    fn engage(&mut self, now: Instant) -> ([bool; 2], Option<Cause>) {
        let mut driven = [false; 2];
        let mut lost = None;
        for axis in Axis::ALL {
            let engagement = &mut self.engagement[axis.index()];
            match self.mode {
                Some(mode) if mode.drives(axis) => {
                    engagement.armed_since.get_or_insert(now);
                    engagement.dropped_since = None;
                    driven[axis.index()] = true;
                }
                None | Some(ControlMode::Manual) => *engagement = Engagement::default(),
                Some(_) => {
                    if engagement.armed_since.is_some() {
                        let dropped = *engagement.dropped_since.get_or_insert(now);
                        if lost.is_none()
                            && elapsed(now, dropped) >= nanos(self.config.availability_debounce)
                        {
                            lost = Some(Cause::AvailabilityLost(axis));
                        }
                    }
                }
            }
        }
        (driven, lost)
    }

    fn feedback_lost(&self, now: Instant, driven: [bool; 2]) -> Option<Cause> {
        let timeout = self.config.feedback_timeout;
        let arrivals = [
            (
                Axis::Steering,
                Feedback::Steering,
                self.steering.map(|(at, _)| at),
            ),
            (
                Axis::Longitudinal,
                Feedback::Velocity,
                self.speed.map(|(at, _)| at),
            ),
            (
                Axis::Longitudinal,
                Feedback::Actuation,
                self.brake.map(|(at, _)| at),
            ),
        ];
        arrivals.into_iter().find_map(|(axis, feedback, last)| {
            let armed = self.engagement[axis.index()].armed_since?;
            (driven[axis.index()] && silent(now, last, armed, timeout))
                .then_some(Cause::FeedbackLost(feedback))
        })
    }

    fn brake_lost(
        &mut self,
        now: Instant,
        command: Option<Command>,
        moving: bool,
    ) -> Option<Cause> {
        let config = self.config;
        let braking = command.is_some_and(|c| c.acceleration <= -config.brake_demand) && moving;
        match self.brake {
            Some((_, report)) if braking && report < config.brake_report_min => {
                let since = *self.brake_short_since.get_or_insert(now);
                (elapsed(now, since) >= nanos(config.brake_response_time))
                    .then_some(Cause::BrakeLost)
            }
            _ => {
                self.brake_short_since = None;
                None
            }
        }
    }

    fn evaluate(&mut self, now: Instant) -> Option<Cause> {
        let config = self.config;
        let (driven, lost) = self.engage(now);
        if let Some(cause) = self.feedback_lost(now, driven).or(lost) {
            return Some(cause);
        }
        let command = self
            .commanded
            .filter(|(at, _)| within(now, Some(*at), config.command_timeout))
            .map(|(_, command)| command);
        let speed = self.speed.map_or(0.0, |(_, speed)| speed);
        let moving = libm::fabs(speed) > config.standstill_speed;
        let acceleration = self.history.acceleration(config.acceleration_window);

        let longitudinal = driven[Axis::Longitudinal.index()];
        let brake = if longitudinal {
            self.brake_lost(now, command, moving)
        } else {
            self.brake_short_since = None;
            None
        };

        let steering = match (command, self.steering) {
            (Some(command), Some((_, achieved))) if driven[Axis::Steering.index()] => {
                self.trackers[Axis::Steering.index()].check(
                    &config.steering,
                    command.steering,
                    achieved,
                    now,
                    Axis::Steering,
                )
            }
            _ => {
                self.trackers[Axis::Steering.index()].reset();
                None
            }
        };

        let tracker = &mut self.trackers[Axis::Longitudinal.index()];
        let accelerating = match command {
            Some(command) if longitudinal => {
                if !moving && command.acceleration <= 0.0 {
                    tracker.reset();
                    None
                } else if let Some(achieved) = acceleration {
                    tracker.check(
                        &config.acceleration,
                        command.acceleration,
                        achieved,
                        now,
                        Axis::Longitudinal,
                    )
                } else {
                    None
                }
            }
            _ => {
                tracker.reset();
                None
            }
        };
        brake.or(steering).or(accelerating)
    }
}

impl StepNode for ActuatorSupervisor {
    type Input = SupervisorInput;
    type Output = SupervisorOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        self.take(input);
        if self.cause.is_some() {
            return SupervisorOutput {
                cause: self.cause,
                raised: None,
            };
        }
        self.cause = self.evaluate(now);
        SupervisorOutput {
            cause: self.cause,
            raised: self.cause.map(|_| FaultCode::ActuatorNotTracking),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use si_core::FaultCode;
    use si_hal::Instant;

    use super::{
        ActuatorSupervisor, Axis, AxisLimits, Cause, Command, ControlMode, Feedback,
        SupervisorConfig, SupervisorInput,
    };
    use crate::StepNode;

    const fn ms(ms: u64) -> Instant {
        Instant::from_nanos(ms * 1_000_000)
    }

    const CONFIG: SupervisorConfig = SupervisorConfig {
        feedback_timeout: Duration::from_millis(50),
        command_timeout: Duration::from_millis(200),
        availability_debounce: Duration::from_millis(100),
        steering: AxisLimits {
            tolerance: 0.05,
            response_time: Duration::from_millis(300),
            min_progress: 0.01,
            settle_time: Duration::from_millis(1_000),
        },
        acceleration: AxisLimits {
            tolerance: 1.0,
            response_time: Duration::from_millis(500),
            min_progress: 0.3,
            settle_time: Duration::from_millis(1_500),
        },
        acceleration_window: Duration::from_millis(200),
        standstill_speed: 0.1,
        brake_demand: 1.0,
        brake_report_min: 0.05,
        brake_response_time: Duration::from_millis(300),
    };

    /// A vehicle the test steps at 100 Hz: what it reports, set directly.
    struct Rig {
        node: ActuatorSupervisor,
        t: u64,
        command: Command,
        speed: f64,
        acceleration: f64,
        steering: f64,
        brake: f64,
        mode: ControlMode,
        silent: Option<super::Feedback>,
        command_silent: bool,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                node: ActuatorSupervisor::new(CONFIG),
                t: 0,
                command: Command::default(),
                speed: 5.0,
                acceleration: 0.0,
                steering: 0.0,
                brake: 0.0,
                mode: ControlMode::Autonomous,
                silent: None,
                command_silent: false,
            }
        }

        /// Steps until `until` ms; the first fault raised, with its time.
        fn run(&mut self, until: u64) -> Option<(u64, Cause)> {
            let mut raised = None;
            while self.t < until {
                self.t += 10;
                let now = ms(self.t);
                self.speed = (self.speed + self.acceleration * 0.01).max(0.0);
                let input = SupervisorInput {
                    commanded: (!self.command_silent).then_some((now, self.command)),
                    speed: (self.silent != Some(Feedback::Velocity)).then_some((now, self.speed)),
                    steering: (self.silent != Some(Feedback::Steering))
                        .then_some((now, self.steering)),
                    brake: (self.silent != Some(Feedback::Actuation)).then_some((now, self.brake)),
                    control_mode: Some(self.mode),
                };
                let output = self.node.step(&input, now);
                if let Some(code) = output.raised {
                    assert_eq!(code, FaultCode::ActuatorNotTracking);
                    assert!(raised.is_none(), "raised twice");
                    raised = Some((self.t, output.cause.expect("a cause")));
                }
            }
            raised
        }
    }

    #[test]
    fn tracking_within_tolerance_raises_nothing() {
        let mut rig = Rig::new();
        rig.command.steering = 0.2;
        rig.steering = 0.17;
        rig.command.acceleration = 0.5;
        rig.acceleration = 0.1;
        assert_eq!(rig.run(5_000), None);
    }

    #[test]
    fn a_steering_offset_beyond_tolerance_is_a_mismatch_at_the_settle_time() {
        let mut rig = Rig::new();
        assert_eq!(rig.run(1_000), None);
        rig.command.steering = 0.3;
        assert_eq!(rig.run(1_010), None);
        rig.steering = 0.2;
        let (at, cause) = rig.run(3_000).expect("a fault");
        assert_eq!(cause, Cause::Mismatch(Axis::Steering));
        assert_eq!(at, 1_010 + 1_000);
    }

    #[test]
    fn stuck_steering_is_a_response_time_violation() {
        let mut rig = Rig::new();
        assert_eq!(rig.run(1_000), None);
        rig.command.steering = -0.2;
        let (at, cause) = rig.run(3_000).expect("a fault");
        assert_eq!(cause, Cause::NoResponse(Axis::Steering));
        assert_eq!(at, 1_010 + 300);
    }

    #[test]
    fn steering_moving_the_wrong_way_has_not_responded() {
        let mut rig = Rig::new();
        rig.command.steering = 0.2;
        rig.steering = 0.1;
        let mut found = None;
        while found.is_none() && rig.t < 2_000 {
            rig.steering -= 0.001;
            found = rig.run(rig.t + 10);
        }
        assert_eq!(found, Some((310, Cause::NoResponse(Axis::Steering))));
    }

    #[test]
    fn a_vehicle_that_does_not_decelerate_has_not_responded() {
        let mut rig = Rig::new();
        rig.speed = 10.0;
        assert_eq!(rig.run(1_000), None);
        rig.command.acceleration = -2.5;
        rig.brake = 0.4;
        let (at, cause) = rig.run(3_000).expect("a fault");
        assert_eq!(cause, Cause::NoResponse(Axis::Longitudinal));
        assert_eq!(at, 1_010 + 500);
    }

    #[test]
    fn a_weak_brake_is_a_mismatch() {
        let mut rig = Rig::new();
        rig.speed = 15.0;
        assert_eq!(rig.run(1_000), None);
        rig.command.acceleration = -2.5;
        rig.brake = 0.4;
        rig.acceleration = -1.0;
        let (at, cause) = rig.run(4_000).expect("a fault");
        assert_eq!(cause, Cause::Mismatch(Axis::Longitudinal));
        assert!((2_500..=2_800).contains(&at), "{at}");
    }

    #[test]
    fn a_brake_report_below_its_minimum_under_braking_is_brake_loss() {
        let mut rig = Rig::new();
        rig.speed = 10.0;
        assert_eq!(rig.run(1_000), None);
        rig.command.acceleration = -2.5;
        rig.acceleration = -2.5;
        rig.brake = 0.01;
        let (at, cause) = rig.run(3_000).expect("a fault");
        assert_eq!(cause, Cause::BrakeLost);
        assert_eq!(at, 1_010 + 300);
    }

    #[test]
    fn the_brake_report_is_not_read_without_a_braking_demand_or_at_standstill() {
        let mut rig = Rig::new();
        rig.command.acceleration = -0.5;
        rig.acceleration = -0.5;
        assert_eq!(rig.run(2_000), None);
        rig.speed = 0.0;
        rig.acceleration = 0.0;
        rig.command.acceleration = -2.5;
        assert_eq!(rig.run(4_000), None);
    }

    #[test]
    fn eps_availability_loss_is_raised_after_the_debounce() {
        let mut rig = Rig::new();
        assert_eq!(rig.run(1_000), None);
        rig.mode = ControlMode::AutonomousVelocityOnly;
        let (at, cause) = rig.run(2_000).expect("a fault");
        assert_eq!(cause, Cause::AvailabilityLost(Axis::Steering));
        assert_eq!(at, 1_010 + 100);
    }

    #[test]
    fn a_drop_shorter_than_the_debounce_is_not_a_loss() {
        let mut rig = Rig::new();
        assert_eq!(rig.run(1_000), None);
        rig.mode = ControlMode::Disengaged;
        assert_eq!(rig.run(1_090), None);
        rig.mode = ControlMode::Autonomous;
        assert_eq!(rig.run(3_000), None);
    }

    #[test]
    fn longitudinal_availability_loss() {
        let mut rig = Rig::new();
        assert_eq!(rig.run(1_000), None);
        rig.mode = ControlMode::AutonomousSteerOnly;
        let (_, cause) = rig.run(2_000).expect("a fault");
        assert_eq!(cause, Cause::AvailabilityLost(Axis::Longitudinal));
    }

    #[test]
    fn the_drivers_override_ends_supervision_without_a_fault() {
        let mut rig = Rig::new();
        assert_eq!(rig.run(1_000), None);
        rig.mode = ControlMode::Manual;
        rig.command.steering = 0.5;
        rig.command.acceleration = -2.5;
        rig.silent = Some(Feedback::Steering);
        assert_eq!(rig.run(5_000), None);
    }

    #[test]
    fn nothing_is_supervised_before_the_first_autonomous_mode() {
        let mut rig = Rig::new();
        rig.mode = ControlMode::NotReady;
        rig.command.steering = 0.5;
        assert_eq!(rig.run(3_000), None);
        rig.mode = ControlMode::Manual;
        assert_eq!(rig.run(5_000), None);
    }

    #[test]
    fn silent_feedback_of_a_driven_axis_is_non_response() {
        for (feedback, from_ms) in [
            (Feedback::Steering, 1_000),
            (Feedback::Velocity, 1_000),
            (Feedback::Actuation, 1_000),
        ] {
            let mut rig = Rig::new();
            assert_eq!(rig.run(from_ms), None);
            rig.silent = Some(feedback);
            let (at, cause) = rig.run(2_000).expect("a fault");
            assert_eq!(cause, Cause::FeedbackLost(feedback));
            assert_eq!(at, from_ms + 50);
        }
    }

    #[test]
    fn feedback_never_heard_counts_from_the_engagement() {
        let mut rig = Rig::new();
        rig.silent = Some(Feedback::Actuation);
        let (at, cause) = rig.run(1_000).expect("a fault");
        assert_eq!(cause, Cause::FeedbackLost(Feedback::Actuation));
        assert_eq!(at, 10 + 50);
    }

    #[test]
    fn a_stale_command_is_not_compared() {
        let mut rig = Rig::new();
        assert_eq!(rig.run(1_000), None);
        rig.command_silent = true;
        rig.node.commanded = Some((
            ms(700),
            Command {
                steering: 0.5,
                acceleration: 0.0,
            },
        ));
        assert_eq!(rig.run(5_000), None);
    }

    #[test]
    fn the_fault_is_latched_and_raised_once() {
        let mut rig = Rig::new();
        rig.command.steering = 0.4;
        let (_, cause) = rig.run(2_000).expect("a fault");
        rig.command.steering = 0.0;
        assert_eq!(rig.run(4_000), None);
        assert_eq!(rig.node.cause(), Some(cause));
    }

    #[test]
    fn every_wire_mode_maps() {
        let drives: [(u8, bool, bool); 8] = [
            (0, false, false),
            (1, true, true),
            (2, true, false),
            (3, false, true),
            (4, false, false),
            (5, false, false),
            (6, false, false),
            (7, false, false),
        ];
        for (wire, steering, longitudinal) in drives {
            let mode = ControlMode::from_wire(wire);
            assert_eq!(mode.drives(Axis::Steering), steering, "{wire}");
            assert_eq!(mode.drives(Axis::Longitudinal), longitudinal, "{wire}");
        }
        assert_eq!(ControlMode::from_wire(4), ControlMode::Manual);
        assert_eq!(ControlMode::from_wire(200), ControlMode::NotReady);
    }
}
