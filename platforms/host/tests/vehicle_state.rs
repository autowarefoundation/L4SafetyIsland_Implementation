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

//! `N4` `si_vehicle_state_estimator` on its node package's parameters,
//! against a scripted vehicle: the chassis status and the island IMU (A4) at
//! 100 Hz and the HPC reference (B9) at 50 Hz, with its divergence reported
//! to the real `N8`.

use std::path::PathBuf;

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{FaultManager, FaultManagerInput, FaultReport, Severity};
use si_nodes::vehicle_state_estimator::{
    ChassisReport, EstimatorConfig, EstimatorInput, ImuSample, IslandOnly, MotionSource, Noise,
    Pose2, PoseSource, Reference, VehicleStateEstimator,
};
use si_platform_host::harness::{
    Rate, Rig, Runner, Trace, assert_golden, format_millis, inputs_of, millis,
};

/// The node package's defaults, the parameters every branch starts from.
const NODE_PARAMS: &str = include_str!(
    "../../../src/autoware_si_vehicle_state_estimator/config/si_vehicle_state_estimator.param.yaml"
);

/// The rate of `N4`'s `tick` path in its contract.
const TICK: Duration = Duration::from_millis(10);

/// `FaultEvent.source` of `N4`.
const N4: u16 = 4;

/// B4 from the B2 road-class bound of a highway (design V1.0 section 3.1,
/// 60 km/h) at the provisional `a_emg` of `I6`, 2.5 m/s^2: 55.6 m.
const B4_SPEED: f64 = 60.0 / 3.6;
const A_EMG: f64 = 2.5;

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

fn config() -> EstimatorConfig {
    EstimatorConfig {
        chassis_timeout: ms("chassis_timeout_ms"),
        imu_timeout: ms("imu_timeout_ms"),
        reference_timeout: ms("reference_timeout_ms"),
        check_window: ms("check_window_ms"),
        max_position_error: thousandths("max_position_error_mm"),
        max_yaw_error: thousandths("max_yaw_error_mrad"),
        max_speed_error: thousandths("max_speed_error_mmps"),
        speed_mismatch_count: param("speed_mismatch_count"),
        noise: Noise {
            speed: thousandths("speed_sd_mmps"),
            imu_yaw_rate: thousandths("imu_yaw_rate_sd_mradps"),
            chassis_yaw_rate: thousandths("chassis_yaw_rate_sd_mradps"),
            imu_acceleration: thousandths("imu_acceleration_sd_mmps2"),
            chassis_acceleration: thousandths("chassis_acceleration_sd_mmps2"),
        },
    }
}

/// The scripted vehicle, integrated finer than the node steps.
#[derive(Clone, Copy)]
struct Vehicle {
    pose: Pose2,
    speed: f64,
    yaw_rate: f64,
    acceleration: f64,
}

impl Vehicle {
    fn advance(&mut self, dt: f64) {
        let sub = dt / 100.0;
        for _ in 0..100 {
            let speed = (self.speed + self.acceleration * sub).max(0.0);
            let distance = f64::midpoint(self.speed, speed) * sub;
            let mid_yaw = self.pose.yaw + 0.5 * self.yaw_rate * sub;
            self.pose.x += distance * mid_yaw.cos();
            self.pose.y += distance * mid_yaw.sin();
            self.pose.yaw += self.yaw_rate * sub;
            self.speed = speed;
        }
        if self.speed == 0.0 {
            self.acceleration = 0.0;
            self.yaw_rate = 0.0;
        }
    }
}

/// What the scenario does to the inputs, from a time in ms.
#[derive(Clone, Copy, Default)]
struct Scenario {
    imu_silent_from: Option<u64>,
    reference_silent_from: Option<u64>,
    /// The reference position walks sideways at this rate, m/s.
    reference_walk: Option<(u64, f64)>,
    brake_from: Option<u64>,
}

/// `N4`, then `N8` with `N4`'s fault event.
struct Chain {
    n4: VehicleStateEstimator,
    n8: FaultManager,
}

struct ChainOutput {
    pose: Option<Pose2>,
    pose_source: PoseSource,
    motion_source: MotionSource,
    yaw_rate_variance: Option<f64>,
    raised: Option<FaultCode>,
    verdict: Option<(Severity, FaultCode)>,
}

impl StepNode for Chain {
    type Input = EstimatorInput;
    type Output = ChainOutput;

    fn step(&mut self, input: &EstimatorInput, now: Instant) -> ChainOutput {
        let n4 = self.n4.step(input, now);
        let mut faults = FaultManagerInput::default();
        faults.reports[0] = n4.raised.map(|code| FaultReport {
            source: N4,
            code: code.as_u32(),
        });
        let n8 = self.n8.step(&faults, now);
        ChainOutput {
            pose: n4.ego.map(|ego| ego.pose),
            pose_source: n4.pose_source,
            motion_source: n4.motion_source,
            yaw_rate_variance: n4.ego.map(|ego| ego.yaw_rate_variance),
            raised: n4.raised,
            verdict: n8.changed.then_some((n8.verdict.severity, n8.verdict.code)),
        }
    }
}

struct VehicleRig {
    vehicle: Vehicle,
    scenario: Scenario,
    last_step: Option<Instant>,
    last_sources: Option<(PoseSource, MotionSource)>,
    worst_error: f64,
    braked_at: Option<Pose2>,
    yaw_rate_variances: Vec<(MotionSource, f64)>,
}

fn since(t: u64, from: Option<u64>) -> bool {
    from.is_some_and(|from| t >= from)
}

#[allow(clippy::cast_precision_loss)]
fn seconds(ms: u64) -> f64 {
    ms as f64 * 1.0e-3
}

impl Rig for VehicleRig {
    type Node = Chain;

    fn inputs(&mut self, now: Instant, _trace: &mut Trace) -> EstimatorInput {
        let t = now.as_nanos() / 1_000_000;
        if let Some(last) = self.last_step {
            let dt = seconds(now.checked_nanos_since(last).unwrap_or(0) / 1_000_000);
            self.vehicle.advance(dt);
        }
        self.last_step = Some(now);
        if self.scenario.brake_from == Some(t) {
            self.vehicle.acceleration = -A_EMG;
            self.braked_at = Some(self.vehicle.pose);
        }
        let v = self.vehicle;
        let chassis = Some((
            now,
            ChassisReport {
                speed: v.speed,
                yaw_rate: v.yaw_rate,
            },
        ));
        let imu = (!since(t, self.scenario.imu_silent_from)).then_some((
            now,
            ImuSample {
                yaw_rate: v.yaw_rate,
                acceleration: v.acceleration,
            },
        ));
        let reference =
            (t % 20 == 0 && !since(t, self.scenario.reference_silent_from)).then(|| {
                let mut pose = v.pose;
                if let Some((from, rate)) = self.scenario.reference_walk {
                    if t >= from {
                        pose.y += seconds(t - from) * rate;
                    }
                }
                (
                    now,
                    Reference {
                        pose,
                        speed: v.speed,
                        position_variance: 0.01,
                        yaw_variance: 0.0001,
                    },
                )
            });
        EstimatorInput {
            chassis,
            imu,
            reference,
        }
    }

    fn outputs(&mut self, now: Instant, output: &ChainOutput, trace: &mut Trace) {
        let sources = (output.pose_source, output.motion_source);
        if self.last_sources != Some(sources) {
            trace.record(
                now,
                "N4",
                &format!(
                    "{} motion={}",
                    pose_source_name(output.pose_source),
                    motion_name(output.motion_source)
                ),
            );
            self.last_sources = Some(sources);
        }
        if let Some(code) = output.raised {
            trace.record(now, "N4", &format!("raised {}", code.name()));
        }
        if let Some((severity, code)) = output.verdict {
            trace.record(
                now,
                "N8",
                &format!("verdict {} {}", severity_name(severity), code.name()),
            );
        }
        if self.braked_at.is_some() {
            if let Some(pose) = output.pose {
                let error = (pose.x - self.vehicle.pose.x).hypot(pose.y - self.vehicle.pose.y);
                self.worst_error = self.worst_error.max(error);
            }
        }
        if let Some(variance) = output.yaw_rate_variance {
            self.yaw_rate_variances
                .push((output.motion_source, variance));
        }
    }
}

const fn pose_source_name(source: PoseSource) -> &'static str {
    match source {
        PoseSource::Reference => "pose=reference",
        PoseSource::Island(IslandOnly::NoReference) => "pose=island no_reference",
        PoseSource::Island(IslandOnly::ReferenceLost) => "pose=island reference_lost",
        PoseSource::Island(IslandOnly::Diverged) => "pose=island diverged",
    }
}

const fn motion_name(source: MotionSource) -> &'static str {
    match source {
        MotionSource::Imu => "imu",
        MotionSource::Chassis => "chassis",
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

fn run(vehicle: Vehicle, scenario: Scenario, end_ms: u64) -> (Trace, VehicleRig) {
    let mut rig = VehicleRig {
        vehicle,
        scenario,
        last_step: None,
        last_sources: None,
        worst_error: 0.0,
        braked_at: None,
        yaw_rate_variances: Vec::new(),
    };
    let mut node = Chain {
        n4: VehicleStateEstimator::new(config()),
        n8: FaultManager::default(),
    };
    let mut runner = Runner::new(TICK);
    runner.run_until(&mut rig, &mut node, millis(end_ms));
    (runner.trace().clone(), rig)
}

const fn cruising(speed: f64, yaw_rate: f64) -> Vehicle {
    Vehicle {
        pose: Pose2 {
            x: 3_000.0,
            y: -1_200.0,
            yaw: 1.0,
        },
        speed,
        yaw_rate,
        acceleration: 0.0,
    }
}

fn events(trace: &Trace, source: &str) -> Vec<String> {
    trace
        .from_source(source)
        .map(|line| format!("{} {}", format_millis(line.at).trim(), line.event))
        .collect()
}

/// The reference agrees for 3 s, then its position walks sideways at 1.5 m/s
/// with its speed right: `N4` goes island-only at the end of the check
/// window and `N8` degrades.
#[test]
fn a_diverging_reference_switches_to_the_island_and_degrades_n8() {
    let scenario = Scenario {
        reference_walk: Some((3_000, 1.5)),
        ..Scenario::default()
    };
    let (trace, _) = run(cruising(10.0, 0.02), scenario, 6_000);
    let n4 = events(&trace, "N4");
    assert_eq!(n4[0], "0.000 pose=reference motion=imu");
    assert_eq!(n4.len(), 3, "{n4:?}");
    assert!(n4[1].ends_with("pose=island diverged motion=imu"), "{n4:?}");
    assert!(n4[2].ends_with("raised ODOMETRY_DIVERGED"), "{n4:?}");
    let verdict = trace.first("N8", "verdict").expect("a verdict");
    assert_eq!(verdict.event, "verdict DEGRADE ODOMETRY_DIVERGED");
    let raised = trace.first("N4", "raised").expect("a raise");
    assert_eq!(verdict.at, raised.at);
    // 1 m at 1.5 m/s is reached after 667 ms; the check closes the window
    // that contains it.
    let after = raised.at.checked_nanos_since(millis(3_000)).expect("after") / 1_000_000;
    assert!(after <= 2_000, "diverged {after} ms into the walk");
    assert_golden(&trace, &golden("vehicle_state.trace"));
}

/// IMU loss: chassis-only with a wider covariance, and no fault.
#[test]
fn imu_loss_is_chassis_only_with_a_wider_covariance() {
    let scenario = Scenario {
        imu_silent_from: Some(1_000),
        ..Scenario::default()
    };
    let (trace, rig) = run(cruising(10.0, 0.02), scenario, 2_000);
    let switched = trace
        .first("N4", "pose=reference motion=chassis")
        .expect("a switch to the chassis");
    let timeout = ms("imu_timeout_ms");
    let expected = millis(1_000 - 10).as_nanos() + u64::try_from(timeout.as_nanos()).expect("ns");
    assert_eq!(switched.at.as_nanos(), expected);
    let with = |source: MotionSource| {
        rig.yaw_rate_variances
            .iter()
            .filter(|(s, _)| *s == source)
            .map(|(_, v)| *v)
            .fold(f64::NAN, f64::max)
    };
    assert!(with(MotionSource::Chassis) > with(MotionSource::Imu));
    assert!(trace.first("N4", "raised").is_none());
    assert!(trace.first("N8", "verdict").is_none());
}

/// Drift against the vehicle's own trajectory over the B4 stopping distance:
/// the reference is lost as the island brakes, on a curve.
#[test]
fn drift_over_the_b4_stopping_distance() {
    for imu_silent_from in [None, Some(0)] {
        let scenario = Scenario {
            imu_silent_from,
            reference_silent_from: Some(1_000),
            brake_from: Some(1_000),
            ..Scenario::default()
        };
        let (trace, rig) = run(cruising(B4_SPEED, 0.05), scenario, 9_000);
        let start = rig.braked_at.expect("braked");
        let stopped = rig.vehicle.pose;
        let distance = (stopped.x - start.x).hypot(stopped.y - start.y);
        assert!(rig.vehicle.speed == 0.0 && distance > 50.0, "{distance} m");
        assert!(
            rig.worst_error < 0.1,
            "drift {} m over {distance} m (IMU silent from {imu_silent_from:?})",
            rig.worst_error
        );
        assert!(trace.first("N4", "pose=island reference_lost").is_some());
        assert!(trace.first("N4", "raised").is_none());
    }
}

/// The A4 and B9 rows of the harness's input table are the rates scripted
/// here.
#[test]
fn the_scripted_rates_match_the_input_table() {
    let rates: Vec<_> = inputs_of("N4").map(|spec| (spec.edge, spec.rate)).collect();
    assert_eq!(
        rates,
        [
            ("A4", Rate::Periodic(TICK)),
            ("A4", Rate::Periodic(TICK)),
            ("B9", Rate::Periodic(2 * TICK)),
        ]
    );
}
