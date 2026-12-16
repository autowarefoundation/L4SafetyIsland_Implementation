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

//! The D1 HPC-loss scenario (WP0-WP3-SafetyFloor.md section 5) against `N2`
//! `si_hpc_supervisor`, fed by the HPC stub, with golden traces.
//!
//! `N2` runs with the defaults of its node package and steps at the P0 cycle.
//! The rig stands in for `N1`: it reports every frame that fails its
//! end-to-end check as `E2E_VERIFY_FAIL` and does not forward it, and it
//! hands `N2` the newest heartbeat and capability vector of each step.

use std::path::PathBuf;

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::hpc_supervisor::{
    Arrival, Availability, HeartbeatSample, HpcState, HpcSupervisor, HpcSupervisorConfig,
    HpcSupervisorInput, HpcSupervisorOutput, StreamBudget,
};
use si_platform_host::harness::{
    Fault, Frame, HpcStub, HpcTopic, Rig, Runner, Trace, assert_golden, format_millis, millis,
};

/// The node package's defaults, the parameters every branch starts from.
const NODE_PARAMS: &str =
    include_str!("../../../src/autoware_si_hpc_supervisor/config/si_hpc_supervisor.param.yaml");

/// The P0 cycle, the rate of `N2`'s `tick` path in its contract.
const TICK: Duration = Duration::from_millis(10);

/// The detection stage of the `hpc_loss` budget (design V1.0 section 9.2,
/// `safety_floor.contract.yaml`): three missed 100 Hz heartbeats.
const DETECTION_BUDGET: Duration = Duration::from_millis(30);

/// The faults start this long after the qualification window, between two
/// heartbeats.
const FAULT_OFFSET_MS: u64 = 105;

fn param_ms(name: &str) -> Duration {
    let value = NODE_PARAMS
        .lines()
        .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':'))
        .unwrap_or_else(|| panic!("{name} is not in the parameter file"));
    Duration::from_millis(value.trim().parse().expect("milliseconds"))
}

fn config() -> HpcSupervisorConfig<1> {
    HpcSupervisorConfig {
        heartbeat_timeout: param_ms("heartbeat_timeout_ms"),
        heartbeat_max_latency: param_ms("heartbeat_max_latency_ms"),
        qualification_window: param_ms("qualification_window_ms"),
        streams: [StreamBudget {
            max_gap: param_ms("capability_max_gap_ms"),
            max_latency: param_ms("capability_max_latency_ms"),
        }],
    }
}

fn ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).expect("milliseconds")
}

fn plus(at: Instant, duration: Duration) -> Instant {
    millis(at.as_nanos() / 1_000_000 + ms(duration))
}

fn state_name(state: HpcState) -> &'static str {
    match state {
        HpcState::Unknown => "unknown",
        HpcState::Qualifying { .. } => "qualifying",
        HpcState::Available => "available",
        HpcState::Invalid => "invalid",
        HpcState::Lost => "lost",
    }
}

/// Feeds `N2` from the HPC stub. Records the stub's frames from
/// `record_from` on, and every change of `N2`'s verdict and every fault.
struct HpcLossRig {
    stub: HpcStub,
    record_from: Instant,
    last_state: Option<&'static str>,
    /// Every output `N2` gave, one per step.
    outputs: Vec<HpcSupervisorOutput>,
}

impl HpcLossRig {
    fn new(record_from: Instant) -> Self {
        Self {
            stub: HpcStub::with_topics(&[HpcTopic::Heartbeat, HpcTopic::Capability]),
            record_from,
            last_state: None,
            outputs: Vec::new(),
        }
    }
}

fn describe(name: &str, frame: &Frame<()>) -> String {
    let stamp = format_millis(frame.stamp);
    let mut text = format!("{name} counter={} stamp={stamp}", frame.counter);
    if !frame.intact {
        text.push_str(" corrupt");
    }
    text
}

impl Rig for HpcLossRig {
    type Node = HpcSupervisor<1>;

    fn inputs(&mut self, now: Instant, trace: &mut Trace) -> HpcSupervisorInput<1> {
        let mut input = HpcSupervisorInput::default();
        for frame in self.stub.due(now) {
            let topic = frame.topic;
            let delivery = frame.delivery;
            if delivery.at >= self.record_from {
                let name = match topic {
                    HpcTopic::Heartbeat => "heartbeat",
                    _ => "capability",
                };
                trace.record(
                    delivery.at,
                    topic.producer(),
                    &describe(name, &delivery.frame),
                );
            }
            if !delivery.frame.intact {
                let fault = FaultCode::E2eVerifyFail.name();
                trace.record(delivery.at, "N1", &format!("fault {fault}"));
                continue;
            }
            let arrival = Arrival {
                at: delivery.at,
                stamp: Some(delivery.frame.stamp),
            };
            match topic {
                HpcTopic::Heartbeat => {
                    input.heartbeat = Some(HeartbeatSample {
                        arrival,
                        sequence: delivery.frame.counter,
                    });
                }
                _ => input.streams[0] = Some(arrival),
            }
        }
        input
    }

    fn outputs(&mut self, now: Instant, output: &HpcSupervisorOutput, trace: &mut Trace) {
        self.outputs.push(*output);
        let state = state_name(output.state);
        if self.last_state != Some(state) {
            let autonomous = output.availability.autonomous;
            trace.record(now, "N2", &format!("{state} autonomous={autonomous}"));
            self.last_state = Some(state);
        }
        for code in output.raised.codes() {
            trace.record(now, "N2", &format!("fault {}", code.name()));
        }
    }
}

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn run(rig: &mut HpcLossRig, end: Instant) -> Trace {
    let mut runner = Runner::new(TICK);
    runner.run_until(rig, &mut HpcSupervisor::new(config()), end);
    runner.trace().clone()
}

fn first_fault_at(trace: &Trace, code: FaultCode) -> Option<Instant> {
    let event = format!("fault {}", code.name());
    trace.first("N2", &event).map(|line| line.at)
}

fn fault_count(trace: &Trace, source: &str, code: FaultCode) -> usize {
    let event = format!("fault {}", code.name());
    trace
        .from_source(source)
        .filter(|line| line.event == event)
        .count()
}

/// The first time after `after` that `N2` changed its verdict to `event`.
fn verdict_at(trace: &Trace, event: &str, after: Instant) -> Option<Instant> {
    trace
        .from_source("N2")
        .find(|line| line.at >= after && line.event == event)
        .map(|line| line.at)
}

/// When the fault starts: after the qualification window, so the HPC is
/// available, and between two heartbeats.
fn fault_start() -> Instant {
    millis(ms(config().qualification_window) + FAULT_OFFSET_MS)
}

/// The heartbeat the fault suppresses first.
fn first_missed_heartbeat() -> Instant {
    let period = ms(HpcTopic::Heartbeat.period());
    millis((ms(config().qualification_window) + FAULT_OFFSET_MS).div_ceil(period) * period)
}

/// Where the golden traces start showing the stub's frames.
fn record_from() -> Instant {
    millis(ms(config().qualification_window) + FAULT_OFFSET_MS - 25)
}

fn assert_within_detection_budget(detected: Instant) {
    let latency = detected
        .checked_nanos_since(first_missed_heartbeat())
        .expect("detected after the first miss");
    assert!(
        u128::from(latency) <= DETECTION_BUDGET.as_nanos(),
        "detected {latency} ns after the first missed heartbeat"
    );
}

/// What `N2` publishes to `I7`: one availability per P0 cycle, `autonomous`
/// in the state `Available` alone, the other modes as the island has them.
fn assert_availability_of_every_step(rig: &HpcLossRig, end: Instant) {
    let cycles = end.as_nanos() / u64::try_from(TICK.as_nanos()).expect("nanoseconds");
    assert!(
        u64::try_from(rig.outputs.len()).expect("a count") >= cycles,
        "one availability per cycle"
    );
    for output in &rig.outputs {
        assert_eq!(
            output.availability,
            Availability {
                autonomous: output.state == HpcState::Available,
                stop: true,
                local: false,
                remote: false,
                emergency_stop: true,
                comfortable_stop: false,
                pull_over: false,
            }
        );
    }
}

#[test]
fn an_hpc_never_seen_gets_an_availability_without_autonomous() {
    let mut rig = HpcLossRig::new(millis(0));
    rig.stub.inject_link(Fault::Stop, millis(0), None);
    let end = millis(2_000);
    let trace = run(&mut rig, end);

    assert_availability_of_every_step(&rig, end);
    assert!(rig.outputs.iter().all(|o| o.state == HpcState::Unknown));
    assert_eq!(trace.from_source("N2").count(), 1, "no fault");
}

#[test]
fn the_availability_follows_the_hpc_through_loss_and_return() {
    let start = fault_start();
    let silence = Duration::from_millis(200);
    let mut rig = HpcLossRig::new(millis(u64::MAX / 1_000_000));
    rig.stub
        .inject_link(Fault::Stop, start, Some(plus(start, silence)));
    let end = plus(
        start,
        silence + config().qualification_window + Duration::from_millis(300),
    );
    run(&mut rig, end);

    assert_availability_of_every_step(&rig, end);
    let mut offers: Vec<bool> = rig
        .outputs
        .iter()
        .map(|o| o.availability.autonomous)
        .collect();
    offers.dedup();
    assert_eq!(offers, [false, true, false, true]);
    let loss = rig
        .outputs
        .windows(2)
        .find(|pair| pair[0].availability.autonomous && !pair[1].availability.autonomous)
        .expect("autonomous withdrawn");
    assert!(loss[1].raised.liveness_lost, "with the fault, in one step");
}

#[test]
fn heartbeat_stop_is_detected_within_the_hpc_loss_budget() {
    let start = fault_start();
    let mut rig = HpcLossRig::new(record_from());
    rig.stub
        .inject(HpcTopic::Heartbeat, Fault::Stop, start, None);
    let trace = run(&mut rig, plus(start, Duration::from_millis(200)));

    assert!(verdict_at(&trace, "available autonomous=true", millis(0)) < Some(start));
    let lost_at = first_fault_at(&trace, FaultCode::HpcLivenessLost).expect("loss detected");
    assert_within_detection_budget(lost_at);
    assert_eq!(fault_count(&trace, "N2", FaultCode::HpcLivenessLost), 1);
    assert_golden(&trace, &golden("hpc_loss_stop.trace"));
}

#[test]
fn frozen_heartbeat_is_a_lost_heartbeat() {
    let start = fault_start();
    let mut rig = HpcLossRig::new(record_from());
    rig.stub
        .inject(HpcTopic::Heartbeat, Fault::Freeze, start, None);
    let trace = run(&mut rig, plus(start, Duration::from_millis(200)));

    let lost_at = first_fault_at(&trace, FaultCode::HpcLivenessLost).expect("loss detected");
    assert_within_detection_budget(lost_at);
    assert_golden(&trace, &golden("hpc_loss_freeze.trace"));
}

#[test]
fn link_loss_is_detected_within_the_hpc_loss_budget() {
    let start = fault_start();
    let mut rig = HpcLossRig::new(record_from());
    rig.stub.inject_link(Fault::Stop, start, None);
    let trace = run(&mut rig, plus(start, Duration::from_millis(400)));

    let lost_at = first_fault_at(&trace, FaultCode::HpcLivenessLost).expect("loss detected");
    assert_within_detection_budget(lost_at);
    assert_eq!(
        first_fault_at(&trace, FaultCode::HpcCommandInvalid),
        None,
        "a lost HPC is not also reported invalid"
    );
    assert_golden(&trace, &golden("hpc_loss_link.trace"));
}

#[test]
fn corrupt_heartbeats_are_reported_one_by_one_without_flapping() {
    let start = fault_start();
    let mut rig = HpcLossRig::new(record_from());
    rig.stub.inject(
        HpcTopic::Heartbeat,
        Fault::Corrupt,
        start,
        Some(plus(start, Duration::from_millis(20))),
    );
    let trace = run(&mut rig, plus(start, Duration::from_millis(200)));

    assert_eq!(fault_count(&trace, "N1", FaultCode::E2eVerifyFail), 2);
    let available = verdict_at(&trace, "available autonomous=true", millis(0)).expect("available");
    assert!(
        trace.from_source("N2").all(|line| line.at <= available),
        "N2 keeps its verdict"
    );
    assert_golden(&trace, &golden("hpc_corrupt.trace"));
}

#[test]
fn a_silent_capability_vector_is_an_invalid_hpc() {
    let start = fault_start();
    let max_gap = config().streams[0].max_gap;
    let mut rig = HpcLossRig::new(plus(start, max_gap));
    rig.stub
        .inject(HpcTopic::Capability, Fault::Stop, start, None);
    let trace = run(&mut rig, plus(start, max_gap + Duration::from_millis(100)));

    let period = ms(HpcTopic::Capability.period());
    let last = millis(ms(Duration::from_nanos(start.as_nanos())) / period * period);
    assert_eq!(
        first_fault_at(&trace, FaultCode::HpcCommandInvalid),
        Some(plus(last, max_gap))
    );
    assert_eq!(first_fault_at(&trace, FaultCode::HpcLivenessLost), None);
    assert_golden(&trace, &golden("hpc_capability_silent.trace"));
}

#[test]
fn a_returning_hpc_is_available_again_after_the_qualification_window() {
    let start = fault_start();
    let window = config().qualification_window;
    let mut rig = HpcLossRig::new(millis(u64::MAX / 1_000_000));
    rig.stub.inject(
        HpcTopic::Heartbeat,
        Fault::Stop,
        start,
        Some(plus(start, Duration::from_millis(100))),
    );
    let trace = run(&mut rig, plus(start, window + Duration::from_millis(300)));

    let lost_at = first_fault_at(&trace, FaultCode::HpcLivenessLost).expect("loss detected");
    assert_within_detection_budget(lost_at);
    let qualifying = verdict_at(&trace, "qualifying autonomous=false", lost_at).expect("back");
    let again = verdict_at(&trace, "available autonomous=true", lost_at).expect("available");
    assert_eq!(again, plus(qualifying, window));
    assert_eq!(fault_count(&trace, "N2", FaultCode::HpcLivenessLost), 1);
    assert_golden(&trace, &golden("hpc_loss_recovery.trace"));
}
