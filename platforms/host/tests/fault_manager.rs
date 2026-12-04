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

//! `N8` `si_fault_manager` against scripted sources (PLAN-S32Z2.md section
//! 2.1): every one of its eleven ports is scripted, connected or not, and the
//! DTCs are persisted through the host's file-backed store across restarts.

use std::path::PathBuf;

use core::time::Duration;

use si_core::{DtcStore, DtcTable, FaultCode, Sensor};
use si_hal::Instant;
use si_nodes::fault_manager::{
    FaultManager, FaultManagerInput, FaultManagerOutput, FaultReport, PORTS, Refusal, Severity,
};
use si_platform_host::FileDtcStore;
use si_platform_host::harness::{Rig, Runner, Script, Trace, assert_golden, millis};

/// Scripts the sources of `N8`, records what it decided, and persists its
/// DTCs.
struct FaultRig {
    reports: Script<FaultReport>,
    fsi: Script<bool>,
    validity: Script<(Sensor, bool)>,
    fsi_level: bool,
    store: FileDtcStore,
}

impl FaultRig {
    fn new(store: FileDtcStore) -> Self {
        Self {
            reports: Script::new(),
            fsi: Script::new(),
            validity: Script::new(),
            fsi_level: false,
            store,
        }
    }
}

fn producer(source: u16) -> &'static str {
    PORTS
        .iter()
        .find(|port| port.sources.contains(&source))
        .map_or("unknown", |port| port.producer)
}

fn code_name(code: u32) -> String {
    FaultCode::from_u32(code).map_or_else(|| format!("#{code}"), |code| code.name().to_owned())
}

const fn sensor_name(sensor: Sensor) -> &'static str {
    match sensor {
        Sensor::Camera => "camera",
        Sensor::Radar => "radar",
        Sensor::Ultrasonic => "ultrasonic",
        Sensor::ImuGnss => "imu_gnss",
        Sensor::Lidar => "lidar",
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

const fn refusal_name(why: Refusal) -> &'static str {
    match why {
        Refusal::UnknownSource => "unknown_source",
        Refusal::Unconnected => "unconnected",
        Refusal::NotInTree => "not_in_tree",
    }
}

impl Rig for FaultRig {
    type Node = FaultManager;

    fn inputs(&mut self, now: Instant, trace: &mut Trace) -> FaultManagerInput {
        let mut input = FaultManagerInput::default();
        for (slot, report) in input.reports.iter_mut().zip(self.reports.due(now)) {
            trace.record(
                now,
                producer(report.source),
                &format!("fault {}", code_name(report.code)),
            );
            *slot = Some(*report);
        }
        for (sensor, valid) in self.validity.due(now) {
            trace.record(
                now,
                "N17",
                &format!("validity {} valid={valid}", sensor_name(*sensor)),
            );
            input.sensor_validity[*sensor as usize] = Some(*valid);
        }
        if let Some(level) = self.fsi.due(now).last() {
            self.fsi_level = **level;
            trace.record(now, "FSI", &format!("soc_error={level}"));
        }
        input.fsi_soc_error = self.fsi_level;
        input
    }

    fn outputs(&mut self, now: Instant, output: &FaultManagerOutput, trace: &mut Trace) {
        for (report, why) in output.refused.iter().flatten() {
            trace.record(
                now,
                "N8",
                &format!(
                    "refused {} from {} {}",
                    code_name(report.code),
                    producer(report.source),
                    refusal_name(*why)
                ),
            );
        }
        for dtc in output.dtc_updates.iter().flatten() {
            let alive: Vec<_> = dtc.alive_sensors.iter().map(sensor_name).collect();
            trace.record(
                now,
                "N8",
                &format!(
                    "dtc {} cycles={} alive=[{}]",
                    dtc.code.name(),
                    dtc.occurrences,
                    alive.join(",")
                ),
            );
            self.store.save(dtc).expect("the DTC store is writable");
        }
        if output.changed {
            trace.record(
                now,
                "N8",
                &format!(
                    "verdict {} {}",
                    severity_name(output.verdict.severity),
                    output.verdict.code.name()
                ),
            );
        }
    }
}

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

/// A fresh store file for one test.
fn store(name: &str) -> FileDtcStore {
    let dir = std::env::temp_dir().join(format!("si-fault-manager-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temporary directory");
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    FileDtcStore::new(path)
}

/// Boot `N8` from `rig`'s store and run it at the P0 cycle up to `end`.
fn run_cycle(rig: &mut FaultRig, end: Instant) -> Trace {
    let stored = rig.store.load().expect("the DTC store is readable");
    let mut node = FaultManager::new(stored);
    let mut runner = Runner::new(Duration::from_millis(10));
    runner.run_until(rig, &mut node, end);
    runner.trace().clone()
}

fn report(source: u16, code: FaultCode) -> FaultReport {
    FaultReport {
        source,
        code: code.as_u32(),
    }
}

#[test]
fn every_port_is_scripted_and_only_connected_ones_set_the_verdict() {
    let mut rig = FaultRig::new(store("ports"));
    // The declared ports first: none of them may move the verdict.
    rig.reports = Script::new()
        .at(millis(10), report(16, FaultCode::SensingBlackout))
        .at(millis(20), report(119, FaultCode::ActuatorNotTracking))
        .at(millis(30), report(120, FaultCode::ActuatorNotTracking))
        .at(millis(40), report(5, FaultCode::SensingBlackout))
        .at(millis(50), report(108, FaultCode::HpcCommandInvalid))
        .at(millis(60), report(21, FaultCode::FsiSocError))
        .at(millis(70), report(23, FaultCode::SensingBlackout))
        // Then the connected ones, least severe first.
        .at(millis(100), report(1, FaultCode::E2eVerifyFail))
        .at(millis(110), report(1, FaultCode::TimeBaseInvalid))
        .at(millis(120), report(2, FaultCode::HpcLivenessLost))
        .at(millis(150), report(9, FaultCode::ActuatorNotTracking))
        .at(millis(160), report(17, FaultCode::SensingBlackout));
    rig.fsi = Script::new().at(millis(130), true);
    let trace = run_cycle(&mut rig, millis(170));

    let first_verdict = trace.first("N8", "verdict").map(|line| line.at);
    assert_eq!(first_verdict, Some(millis(110)), "TIME_BASE_INVALID");
    let refused = trace
        .from_source("N8")
        .filter(|line| line.event.ends_with(" unconnected"))
        .count();
    assert_eq!(refused, 7, "every report of a declared port");
    assert_golden(&trace, &golden("fault_manager_ports.trace"));
}

#[test]
fn the_fsi_line_is_the_highest_priority_source() {
    let mut rig = FaultRig::new(store("fsi"));
    rig.reports = Script::new().at(millis(7), report(2, FaultCode::HpcLivenessLost));
    rig.fsi = Script::new().at(millis(7), true);
    // The package steps on the line's edge; at a 1 ms step the verdict must
    // leave on the step that reads it (design V1.0 section 9.2: <= 1 ms).
    let stored = rig.store.load().expect("readable");
    let mut runner = Runner::new(Duration::from_millis(1));
    runner.run_until(&mut rig, &mut FaultManager::new(stored), millis(20));
    let trace = runner.trace();

    let verdict = trace.first("N8", "verdict").expect("a verdict");
    assert_eq!(verdict.at, millis(7));
    assert_eq!(verdict.event, "verdict HPC_LOST FSI_SOC_ERROR");
}

#[test]
fn dtcs_persist_across_drive_cycles() {
    let mut rig = FaultRig::new(store("persist"));
    rig.validity = Script::new()
        .at(millis(0), (Sensor::Camera, true))
        .at(millis(0), (Sensor::Radar, true))
        .at(millis(0), (Sensor::ImuGnss, true))
        .at(millis(40), (Sensor::Camera, false));
    rig.reports = Script::new()
        .at(millis(40), report(17, FaultCode::SensingBlackout))
        .at(millis(60), report(17, FaultCode::SensingBlackout));
    let first = run_cycle(&mut rig, millis(80));

    // A restart: the same file, a new node, a drive cycle with no fault.
    let mut rig = FaultRig::new(FileDtcStore::new(rig.store_path()));
    let table = rig.store.load().expect("readable");
    let dtc = *table.get(FaultCode::SensingBlackout).expect("persisted");
    assert_eq!(dtc.occurrences, 1);
    assert_eq!(dtc.alive_sensors.iter().count(), 2, "radar and IMU/GNSS");
    let quiet = run_cycle(&mut rig, millis(30));
    assert!(
        quiet.first("N8", "verdict").is_none(),
        "a DTC is not a fault"
    );

    // A third drive cycle raises it again.
    rig.reports = Script::new().at(millis(20), report(17, FaultCode::SensingBlackout));
    let third = run_cycle(&mut rig, millis(30));
    let table = rig.store.load().expect("readable");
    assert_eq!(
        table
            .get(FaultCode::SensingBlackout)
            .map(|dtc| dtc.occurrences),
        Some(2)
    );

    let mut trace = first;
    for line in third.lines() {
        trace.record(line.at, &line.source, &format!("cycle-3 {}", line.event));
    }
    assert_golden(&trace, &golden("fault_manager_dtc.trace"));
}

#[test]
fn a_torn_record_is_skipped_and_the_rest_survive() {
    let mut rig = FaultRig::new(store("torn"));
    rig.reports = Script::new()
        .at(millis(10), report(9, FaultCode::ActuatorNotTracking))
        .at(millis(10), report(1, FaultCode::E2eVerifyFail));
    run_cycle(&mut rig, millis(10));
    let path = rig.store_path();
    let mut bytes = std::fs::read(&path).expect("written");
    bytes[3] ^= 0xff;
    std::fs::write(&path, bytes).expect("rewritten");

    let table: DtcTable = FileDtcStore::new(path).load().expect("readable");
    let codes: Vec<_> = table.iter().map(|dtc| dtc.code).collect();
    assert_eq!(codes.len(), 1);
}

impl FaultRig {
    fn store_path(&self) -> PathBuf {
        self.store.path().to_path_buf()
    }
}
