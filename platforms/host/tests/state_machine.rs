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

//! `N3` `si_state_machine` behind `N8` `si_fault_manager`, on the D1
//! scenarios of WP0-WP3-SafetyFloor.md section 5 with scripted fault
//! sources (PLAN-S32Z2.md section 2.1), and its modes against the message
//! constants.

use std::path::PathBuf;

use core::time::Duration;

use si_core::FaultCode;
use si_core::island_mode::Mode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{FaultManager, FaultManagerInput, FaultReport};
use si_nodes::state_machine::{StateMachine, StateMachineConfig, StateMachineInput};
use si_platform_host::harness::{Rig, Runner, Script, Trace, assert_golden, millis};

const ISLAND_MODE_MSG: &str =
    include_str!("../../../src/autoware_safety_island_msgs/msg/IslandMode.msg");
const ISLAND_STATE_MSG: &str =
    include_str!("../../../src/autoware_safety_island_msgs/msg/IslandState.msg");

/// `N8` feeding `N3` within one P0 cycle, as the decision stage of design
/// V1.0 section 9.2 runs them.
struct Floor {
    n8: FaultManager,
    n3: StateMachine,
}

struct FloorInput {
    faults: FaultManagerInput,
    island: StateMachineInput,
}

impl StepNode for Floor {
    type Input = FloorInput;
    type Output = (Mode, FaultCode);

    fn step(&mut self, input: &FloorInput, now: Instant) -> (Mode, FaultCode) {
        let verdict = self.n8.step(&input.faults, now).verdict;
        let island = StateMachineInput {
            verdict: Some(verdict),
            ..input.island
        };
        let output = self.n3.step(&island, now);
        (output.mode, output.status.fault_code)
    }
}

/// Scripts the fault sources and the vehicle; the HPC is engaged and the
/// self-test passes from the start.
struct FloorRig {
    reports: Script<FaultReport>,
    standstill: Script<bool>,
    standstill_level: bool,
    last: Option<Mode>,
}

impl FloorRig {
    fn new(reports: Script<FaultReport>, standstill: Script<bool>) -> Self {
        Self {
            reports,
            standstill,
            standstill_level: false,
            last: None,
        }
    }
}

fn producer(source: u16) -> String {
    format!("N{source}")
}

impl Rig for FloorRig {
    type Node = Floor;

    fn inputs(&mut self, now: Instant, trace: &mut Trace) -> FloorInput {
        let mut faults = FaultManagerInput::default();
        for (slot, report) in faults.reports.iter_mut().zip(self.reports.due(now)) {
            let name = FaultCode::from_u32(report.code).map_or("?", FaultCode::name);
            trace.record(now, &producer(report.source), &format!("fault {name}"));
            *slot = Some(*report);
        }
        if let Some(level) = self.standstill.due(now).last() {
            self.standstill_level = **level;
            trace.record(now, "I16", &format!("standstill={level}"));
        }
        FloorInput {
            faults,
            island: StateMachineInput {
                self_test_passed: true,
                engaged: true,
                standstill: self.standstill_level,
                ..StateMachineInput::default()
            },
        }
    }

    fn outputs(&mut self, now: Instant, output: &(Mode, FaultCode), trace: &mut Trace) {
        let (mode, code) = *output;
        if self.last != Some(mode) {
            trace.record(
                now,
                "N3",
                &format!("mode {} fault {}", mode.name(), code.name()),
            );
            self.last = Some(mode);
        }
    }
}

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn run(rig: &mut FloorRig, end: Instant) -> Trace {
    let mut floor = Floor {
        n8: FaultManager::default(),
        n3: StateMachine::new(StateMachineConfig::WP3),
    };
    let mut runner = Runner::new(Duration::from_millis(10));
    runner.run_until(rig, &mut floor, end);
    runner.trace().clone()
}

fn report(source: u16, code: FaultCode) -> FaultReport {
    FaultReport {
        source,
        code: code.as_u32(),
    }
}

fn entries(trace: &Trace, mode: Mode) -> usize {
    let prefix = format!("mode {} ", mode.name());
    trace
        .from_source("N3")
        .filter(|line| line.event.starts_with(&prefix))
        .count()
}

fn mode_at(trace: &Trace, mode: Mode) -> Option<Instant> {
    trace
        .first("N3", &format!("mode {} ", mode.name()))
        .map(|line| line.at)
}

#[test]
fn hpc_loss_takes_the_bounded_stop_with_the_guards_stubbed() {
    let mut rig = FloorRig::new(
        Script::new().at(millis(100), report(2, FaultCode::HpcLivenessLost)),
        Script::new().at(millis(400), true),
    );
    let trace = run(&mut rig, millis(450));

    assert_eq!(mode_at(&trace, Mode::MrmPrepare), Some(millis(100)));
    assert_eq!(
        mode_at(&trace, Mode::LaneKeepHold),
        None,
        "B2 guard stubbed"
    );
    assert_eq!(mode_at(&trace, Mode::SafeStop), Some(millis(410)));
    assert_golden(&trace, &golden("state_machine_hpc_loss.trace"));
}

#[test]
fn camera_blackout_while_driving_is_b4_on_the_same_cycle() {
    let mut rig = FloorRig::new(
        Script::new().at(millis(100), report(17, FaultCode::SensingBlackout)),
        Script::new().at(millis(300), true),
    );
    let trace = run(&mut rig, millis(350));

    assert_eq!(mode_at(&trace, Mode::EmergencyStop), Some(millis(100)));
    assert_eq!(mode_at(&trace, Mode::SafeStop), Some(millis(300)));
    assert_eq!(entries(&trace, Mode::EmergencyStop), 1, "SAFE_STOP holds");
    assert_golden(&trace, &golden("state_machine_blackout.trace"));
}

#[test]
fn blackout_while_already_stopping_enters_b4_with_no_exit_back_up() {
    let mut rig = FloorRig::new(
        Script::new()
            .at(millis(100), report(2, FaultCode::HpcLivenessLost))
            .at(millis(200), report(17, FaultCode::SensingBlackout)),
        Script::new().at(millis(400), true),
    );
    let trace = run(&mut rig, millis(500));

    assert_eq!(mode_at(&trace, Mode::MrmExecute), Some(millis(110)));
    assert_eq!(mode_at(&trace, Mode::EmergencyStop), Some(millis(200)));
    assert_eq!(mode_at(&trace, Mode::MrmComplete), None);
    assert_eq!(mode_at(&trace, Mode::SafeStop), Some(millis(400)));
    assert_golden(
        &trace,
        &golden("state_machine_blackout_while_stopping.trace"),
    );
}

#[test]
fn actuators_not_tracking_is_b4() {
    let mut rig = FloorRig::new(
        Script::new().at(millis(100), report(9, FaultCode::ActuatorNotTracking)),
        Script::new(),
    );
    let trace = run(&mut rig, millis(150));
    assert_eq!(mode_at(&trace, Mode::EmergencyStop), Some(millis(100)));
}

#[test]
fn a_rejected_frame_changes_no_behaviour() {
    let mut rig = FloorRig::new(
        Script::new()
            .at(millis(100), report(1, FaultCode::E2eVerifyFail))
            .at(millis(110), report(1, FaultCode::E2eVerifyFail)),
        Script::new(),
    );
    let trace = run(&mut rig, millis(200));
    let modes: Vec<_> = trace
        .from_source("N3")
        .map(|line| line.event.clone())
        .collect();
    assert_eq!(
        modes.last().map(String::as_str),
        Some("mode ADS_ACTIVE fault NONE")
    );
}

/// The `uint8 MODE_<NAME> = <number>` constants of a message, in file order.
fn modes_in(message: &str) -> Vec<(String, u8)> {
    message
        .lines()
        .filter_map(|line| line.trim().strip_prefix("uint8 MODE_"))
        .map(|rest| {
            let (name, number) = rest.split_once('=').expect("a value");
            (
                name.trim().to_owned(),
                number.trim().parse().expect("a number"),
            )
        })
        .collect()
}

#[test]
fn modes_match_island_mode_and_island_state() {
    let table: Vec<_> = Mode::ALL
        .iter()
        .map(|mode| (mode.name().to_owned(), mode.as_u8()))
        .collect();
    assert_eq!(modes_in(ISLAND_MODE_MSG), table, "IslandMode.msg");
    assert_eq!(modes_in(ISLAND_STATE_MSG), table, "IslandState.msg");
}
