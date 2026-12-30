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

//! `N9` `si_actuator_supervisor` on its node package's parameters, against
//! a scripted command of `I1` (F6) and a scripted vehicle behind `I16` (F5)
//! at 100 Hz, with its fault reported to the real `N8`.
//!
//! The repository holds no recorded vehicle data, so the no-false-positive
//! case runs on a synthetic drive shaped like one: actuator dead times and
//! lags, sensor noise, the gate's rate limits on the command, stops at
//! standstill and an `I6` emergency stop.

use std::path::PathBuf;

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::actuator_supervisor::{
    ActuatorSupervisor, Axis, AxisLimits, Cause, Command, ControlMode, SupervisorConfig,
    SupervisorInput,
};
use si_nodes::fault_manager::{FaultManager, FaultManagerInput, FaultReport, Severity};
use si_platform_host::harness::{Rate, Rig, Runner, Trace, assert_golden, inputs_of, millis};

/// The node package's defaults, the parameters every branch starts from.
const NODE_PARAMS: &str = include_str!(
    "../../../src/autoware_si_actuator_supervisor/config/si_actuator_supervisor.param.yaml"
);

/// The rate of `N9`'s `tick` path in its contract, and of F5 and F6.
const TICK: Duration = Duration::from_millis(10);
const DT: f64 = 0.01;

/// `FaultEvent.source` of `N9`.
const N9: u16 = 9;

/// `I6`'s emergency stop (its parameter file): `a_emg` reached at
/// `target_jerk`.
const A_EMG: f64 = -2.5;
const EMG_JERK: f64 = 1.5;
/// The command's limits, inside the gate's nominal filter
/// (`autoware_control_command_gate`'s config): steering rate and jerk.
const STEER_RATE: f64 = 0.3;
const JERK: f64 = 1.5;
/// The vehicle: actuator dead times and first-order lags, and the noise of
/// its reports.
const STEER_DEAD_STEPS: usize = 4;
const STEER_LAG: f64 = 0.1;
const ACCEL_DEAD_STEPS: usize = 6;
const ACCEL_LAG: f64 = 0.25;
const SPEED_NOISE: f64 = 0.03;
const STEER_NOISE: f64 = 0.003;
const BRAKE_NOISE: f64 = 0.01;
/// The brake report per m/s^2 of braking demand, the vehicle's own scale.
const BRAKE_PER_DECEL: f64 = 0.25;
/// The stop hold at standstill, as Autoware's controllers command it.
const STOP_HOLD: f64 = -0.5;

fn param(name: &str) -> u32 {
    let value = NODE_PARAMS
        .lines()
        .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':'))
        .unwrap_or_else(|| panic!("{name} is not in the parameter file"));
    value.trim().parse().expect("an integer")
}

fn ms(name: &str) -> Duration {
    Duration::from_millis(u64::from(param(name)))
}

fn thousandths(name: &str) -> f64 {
    f64::from(param(name)) * 1.0e-3
}

fn config() -> SupervisorConfig {
    SupervisorConfig {
        feedback_timeout: ms("feedback_timeout_ms"),
        command_timeout: ms("command_timeout_ms"),
        availability_debounce: ms("availability_debounce_ms"),
        steering: AxisLimits {
            tolerance: thousandths("steer_tolerance_mrad"),
            response_time: ms("steer_response_time_ms"),
            min_progress: thousandths("steer_min_progress_mrad"),
            settle_time: ms("steer_settle_time_ms"),
        },
        acceleration: AxisLimits {
            tolerance: thousandths("accel_tolerance_mmps2"),
            response_time: ms("accel_response_time_ms"),
            min_progress: thousandths("accel_min_progress_mmps2"),
            settle_time: ms("accel_settle_time_ms"),
        },
        acceleration_window: ms("accel_window_ms"),
        standstill_speed: thousandths("standstill_speed_mmps"),
        brake_demand: thousandths("brake_demand_mmps2"),
        brake_report_min: thousandths("brake_report_min_milli"),
        brake_response_time: ms("brake_response_time_ms"),
    }
}

/// What the command of `I1` aims at, by time in ms.
#[derive(Clone, Copy)]
enum Profile {
    /// A 90 s drive: launch, lane changes, a stop at a light, a curve, and
    /// an `I6` emergency stop at 80 s.
    Drive,
    /// Cruising at `speed` until `I6` stops the vehicle at `at`.
    Stop { speed: f64, at: u64 },
    /// Cruising at 5 m/s, turning into a steady `angle` from `at`.
    Curve { at: u64, angle: f64 },
}

impl Profile {
    const fn start_speed(self) -> f64 {
        match self {
            Self::Drive => 0.0,
            Self::Stop { speed, .. } => speed,
            Self::Curve { .. } => 5.0,
        }
    }

    /// The acceleration and steering angle aimed at, and whether `I6`
    /// commands (its own jerk).
    fn target(self, t: u64, speed: f64) -> (f64, f64, bool) {
        let s = seconds(t);
        let hold = |a: f64| {
            if speed <= 0.0 && a <= 0.0 {
                STOP_HOLD
            } else {
                a
            }
        };
        match self {
            Self::Drive => {
                let lane_change = |from: f64| {
                    if (from..from + 4.0).contains(&s) {
                        0.04 * (core::f64::consts::TAU * (s - from) / 4.0).sin()
                    } else {
                        0.0
                    }
                };
                let steering = lane_change(15.0)
                    + lane_change(25.0)
                    + if (60.0..72.0).contains(&s) { 0.12 } else { 0.0 };
                let acceleration = match s {
                    s if s < 10.0 => 1.0,
                    s if s < 40.0 => 0.0,
                    s if s < 50.0 => hold(if speed > 0.0 { -1.5 } else { 0.0 }),
                    s if s < 58.0 => 1.0,
                    s if s < 80.0 => 0.0,
                    _ => hold(A_EMG),
                };
                (acceleration, steering, s >= 80.0)
            }
            Self::Stop { at, .. } => {
                let stopping = t >= at;
                (hold(if stopping { A_EMG } else { 0.0 }), 0.0, stopping)
            }
            Self::Curve { at, angle } => (0.0, if t >= at { angle } else { 0.0 }, false),
        }
    }
}

/// What goes wrong with the vehicle, from a time in ms.
#[derive(Clone, Copy, Default)]
struct Faults {
    /// The EPS holds its angle.
    stuck_steering: Option<u64>,
    /// The EPS reaches only this share of the command.
    weak_steering: Option<(u64, f64)>,
    /// The actuator gateway ignores the brake: no deceleration and no
    /// brake report (WP0-WP3-SafetyFloor.md section 5, D1).
    no_brake: Option<u64>,
    /// The brake works, its report reads zero.
    brake_report_lost: Option<u64>,
    /// The control mode changes.
    mode: Option<(u64, ControlMode)>,
}

fn since(t: u64, from: Option<u64>) -> bool {
    from.is_some_and(|from| t >= from)
}

#[allow(clippy::cast_precision_loss)]
fn seconds(ms: u64) -> f64 {
    ms as f64 * 1.0e-3
}

/// Deterministic pseudo-random noise in [-1, 1).
struct Noise(u64);

impl Noise {
    #[allow(clippy::cast_precision_loss)]
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
    }
}

/// `N9`, then `N8` with `N9`'s fault event.
struct Chain {
    n9: ActuatorSupervisor,
    n8: FaultManager,
}

struct ChainOutput {
    cause: Option<Cause>,
    raised: Option<FaultCode>,
    verdict: Option<(Severity, FaultCode)>,
}

impl StepNode for Chain {
    type Input = SupervisorInput;
    type Output = ChainOutput;

    fn step(&mut self, input: &SupervisorInput, now: Instant) -> ChainOutput {
        let n9 = self.n9.step(input, now);
        let mut faults = FaultManagerInput::default();
        faults.reports[0] = n9.raised.map(|code| FaultReport {
            source: N9,
            code: code.as_u32(),
        });
        let n8 = self.n8.step(&faults, now);
        ChainOutput {
            cause: n9.cause,
            raised: n9.raised,
            verdict: n8.changed.then_some((n8.verdict.severity, n8.verdict.code)),
        }
    }
}

struct VehicleRig {
    profile: Profile,
    faults: Faults,
    noise: Noise,
    command: Command,
    commands: Vec<Command>,
    steering: f64,
    acceleration: f64,
    speed: f64,
    worst_steering_error: f64,
    braking_demand_from: Option<u64>,
}

impl VehicleRig {
    fn new(profile: Profile, faults: Faults) -> Self {
        Self {
            profile,
            faults,
            noise: Noise(0x9E37_79B9_7F4A_7C15),
            command: Command::default(),
            commands: Vec::new(),
            steering: 0.0,
            acceleration: 0.0,
            speed: profile.start_speed(),
            worst_steering_error: 0.0,
            braking_demand_from: None,
        }
    }

    /// The command of `I1`: the profile's target through the gate's rate
    /// limits, or `I6`'s jerk.
    fn command(&mut self, t: u64) {
        let (acceleration, steering, emergency) = self.profile.target(t, self.speed);
        let jerk = if emergency { EMG_JERK } else { JERK };
        let step = |from: f64, to: f64, rate: f64| from + (to - from).clamp(-rate * DT, rate * DT);
        self.command = Command {
            steering: step(self.command.steering, steering, STEER_RATE),
            acceleration: step(self.command.acceleration, acceleration, jerk),
        };
        self.commands.push(self.command);
    }

    fn delayed(&self, steps: usize) -> Command {
        let n = self.commands.len();
        self.commands
            .get(n.saturating_sub(steps + 1))
            .copied()
            .unwrap_or_default()
    }

    /// The vehicle over one step.
    fn advance(&mut self, t: u64) {
        let steer_command = self.delayed(STEER_DEAD_STEPS).steering;
        let steer_target = match self.faults.weak_steering {
            Some((from, gain)) if t >= from => steer_command * gain,
            _ => steer_command,
        };
        if !since(t, self.faults.stuck_steering) {
            self.steering += (steer_target - self.steering) * DT / STEER_LAG;
        }
        let mut accel_command = self.delayed(ACCEL_DEAD_STEPS).acceleration;
        if since(t, self.faults.no_brake) {
            accel_command = accel_command.max(0.0);
        }
        self.acceleration += (accel_command - self.acceleration) * DT / ACCEL_LAG;
        self.speed = (self.speed + self.acceleration * DT).max(0.0);
        if self.speed == 0.0 {
            self.acceleration = self.acceleration.max(0.0);
        }
    }

    fn brake_report(&mut self, t: u64) -> f64 {
        let demand = -self.delayed(ACCEL_DEAD_STEPS).acceleration;
        if since(t, self.faults.no_brake) || since(t, self.faults.brake_report_lost) {
            return 0.0;
        }
        (demand * BRAKE_PER_DECEL + BRAKE_NOISE * self.noise.next()).max(0.0)
    }
}

impl Rig for VehicleRig {
    type Node = Chain;

    fn inputs(&mut self, now: Instant, _trace: &mut Trace) -> SupervisorInput {
        let t = now.as_nanos() / 1_000_000;
        self.command(t);
        self.advance(t);
        let demand = self.command.acceleration <= -thousandths("brake_demand_mmps2");
        if demand && self.braking_demand_from.is_none() {
            self.braking_demand_from = Some(t);
        }
        let mode = match self.faults.mode {
            Some((from, mode)) if t >= from => mode,
            _ => ControlMode::Autonomous,
        };
        let speed = (self.speed + SPEED_NOISE * self.noise.next()).max(0.0);
        let steering = self.steering + STEER_NOISE * self.noise.next();
        let brake = self.brake_report(t);
        SupervisorInput {
            commanded: Some((now, self.command)),
            speed: Some((now, speed)),
            steering: Some((now, steering)),
            brake: Some((now, brake)),
            control_mode: Some(mode),
        }
    }

    fn outputs(&mut self, now: Instant, output: &ChainOutput, trace: &mut Trace) {
        self.worst_steering_error = self
            .worst_steering_error
            .max((self.command.steering - self.steering).abs());
        if let (Some(code), Some(cause)) = (output.raised, output.cause) {
            trace.record(
                now,
                "N9",
                &format!("raised {}: {}", code.name(), cause.name()),
            );
        }
        if let Some((severity, code)) = output.verdict {
            trace.record(
                now,
                "N8",
                &format!("verdict {} {}", severity_name(severity), code.name()),
            );
        }
    }
}

const fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::None => "NONE",
        Severity::Degrade => "DEGRADE",
        Severity::HpcLost => "HPC_LOST",
        Severity::Blackout => "BLACKOUT",
    }
}

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn run(profile: Profile, faults: Faults, end_ms: u64) -> (Trace, VehicleRig, Option<Cause>) {
    let mut rig = VehicleRig::new(profile, faults);
    let mut node = Chain {
        n9: ActuatorSupervisor::new(config()),
        n8: FaultManager::default(),
    };
    let mut runner = Runner::new(TICK);
    runner.run_until(&mut rig, &mut node, millis(end_ms));
    let cause = node.n9.cause();
    (runner.trace().clone(), rig, cause)
}

fn raised_ms(trace: &Trace) -> u64 {
    trace.first("N9", "raised").expect("a raise").at.as_nanos() / 1_000_000
}

fn ms_of(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).expect("ms")
}

/// No false positive over a drive with lags, dead times, noise, stops and
/// an emergency stop.
#[test]
fn normal_tracking_raises_nothing() {
    let (trace, rig, cause) = run(Profile::Drive, Faults::default(), 90_000);
    assert_eq!(cause, None, "{}", trace.render());
    assert!(trace.first("N8", "verdict").is_none());
    assert!(rig.speed == 0.0, "the drive ends at standstill");
    assert!(
        rig.worst_steering_error > 0.0 && rig.worst_steering_error < 0.05,
        "{}",
        rig.worst_steering_error
    );
}

/// D1 "actuators not tracking during B4": the gateway ignores the brake
/// while `I6` stops the vehicle. The brake report stays below its minimum
/// past the brake response time, and `N8` enters B4.
#[test]
fn an_ignored_brake_during_the_emergency_stop_enters_b4() {
    let faults = Faults {
        no_brake: Some(0),
        ..Faults::default()
    };
    let (trace, rig, cause) = run(
        Profile::Stop {
            speed: 8.0,
            at: 1_000,
        },
        faults,
        4_000,
    );
    assert_eq!(cause, Some(Cause::BrakeLost));
    let demand = rig.braking_demand_from.expect("a braking demand");
    let response = ms_of(ms("brake_response_time_ms"));
    assert_eq!(raised_ms(&trace), demand + response);
    let verdict = trace.first("N8", "verdict").expect("a verdict");
    assert_eq!(verdict.event, "verdict BLACKOUT ACTUATOR_NOT_TRACKING");
    assert_golden(&trace, &golden("actuator_supervisor_b4.trace"));
}

/// Response-time violation: the EPS holds its angle as a curve begins.
#[test]
fn stuck_steering_is_a_response_time_violation() {
    let faults = Faults {
        stuck_steering: Some(1_000),
        ..Faults::default()
    };
    let (trace, _, cause) = run(
        Profile::Curve {
            at: 2_000,
            angle: 0.2,
        },
        faults,
        5_000,
    );
    assert_eq!(cause, Some(Cause::NoResponse(Axis::Steering)));
    // The command climbs 3 mrad a step (STEER_RATE) from 2 s.
    let steps = u64::from(param("steer_tolerance_mrad").div_ceil(3));
    let opened = 2_000 + 10 * (steps - 1);
    let at = raised_ms(&trace);
    let response = ms_of(ms("steer_response_time_ms"));
    assert!(
        (opened + response - 10..=opened + response + 30).contains(&at),
        "raised at {at} ms, excursion from about {opened} ms"
    );
}

/// Mismatch beyond tolerance: the EPS turns, but only halfway.
#[test]
fn weak_steering_is_a_mismatch_beyond_tolerance() {
    let faults = Faults {
        weak_steering: Some((0, 0.5)),
        ..Faults::default()
    };
    let (trace, _, cause) = run(
        Profile::Curve {
            at: 1_000,
            angle: 0.2,
        },
        faults,
        5_000,
    );
    assert_eq!(cause, Some(Cause::Mismatch(Axis::Steering)));
    let settle = ms_of(ms("steer_settle_time_ms"));
    let at = raised_ms(&trace);
    assert!(
        (1_000 + settle..=1_000 + settle + 700).contains(&at),
        "raised at {at} ms"
    );
}

/// Brake-pressure loss: the brake works but its report falls to zero
/// during the stop.
#[test]
fn a_lost_brake_report_under_braking_is_brake_loss() {
    let faults = Faults {
        brake_report_lost: Some(2_500),
        ..Faults::default()
    };
    let (trace, _, cause) = run(
        Profile::Stop {
            speed: 8.0,
            at: 1_000,
        },
        faults,
        5_000,
    );
    assert_eq!(cause, Some(Cause::BrakeLost));
    let response = ms_of(ms("brake_response_time_ms"));
    assert_eq!(raised_ms(&trace), 2_500 + response);
}

/// EPS-availability loss: the vehicle leaves only the longitudinal axis to
/// the island.
#[test]
fn eps_availability_loss() {
    let faults = Faults {
        mode: Some((2_000, ControlMode::AutonomousVelocityOnly)),
        ..Faults::default()
    };
    let (trace, _, cause) = run(
        Profile::Curve {
            at: 1_000,
            angle: 0.1,
        },
        faults,
        4_000,
    );
    assert_eq!(cause, Some(Cause::AvailabilityLost(Axis::Steering)));
    let debounce = ms_of(ms("availability_debounce_ms"));
    assert_eq!(raised_ms(&trace), 2_000 + debounce);
}

/// The driver's override is not a fault, and ends supervision.
#[test]
fn the_drivers_override_ends_supervision() {
    let faults = Faults {
        mode: Some((1_500, ControlMode::Manual)),
        stuck_steering: Some(1_500),
        no_brake: Some(1_500),
        ..Faults::default()
    };
    let (trace, _, cause) = run(
        Profile::Stop {
            speed: 8.0,
            at: 2_000,
        },
        faults,
        6_000,
    );
    assert_eq!(cause, None, "{}", trace.render());
}

/// The F5 and F6 rows of the harness's input table are the rates scripted
/// here.
#[test]
fn the_scripted_rates_match_the_input_table() {
    let rates: Vec<_> = inputs_of("N9").map(|spec| (spec.edge, spec.rate)).collect();
    assert_eq!(
        rates,
        [("F5", Rate::Periodic(TICK)), ("F6", Rate::Periodic(TICK))]
    );
}
