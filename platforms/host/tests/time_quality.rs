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

//! `N12` `si_time_quality_monitor` against a scripted gPTP stack (A2, the
//! WP1 input, PLAN-S32Z2.md section 2.1), with `N1` scripted as the relay of
//! its `TIME_BASE_INVALID` to the real `N8` (B15).

use std::path::PathBuf;

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{FaultManager, FaultManagerInput, FaultReport, Severity};
use si_nodes::time_quality_monitor::{
    Invalidity, SyncReport, SyncReports, TimeBase, TimeQualityConfig, TimeQualityInput,
    TimeQualityMonitor,
};
use si_platform_host::harness::{
    Rig, Runner, Script, Trace, assert_golden, format_millis, inputs_of, millis,
};

/// The node package's defaults, the parameters every branch starts from.
const NODE_PARAMS: &str = include_str!(
    "../../../src/autoware_si_time_quality_monitor/config/si_time_quality_monitor.param.yaml"
);

const TIME_BASE_STATUS_MSG: &str =
    include_str!("../../../src/autoware_safety_island_msgs/msg/TimeBaseStatus.msg");

/// The rate of `N12`'s `tick` path in its contract.
const TICK: Duration = Duration::from_secs(1);

/// The 802.1AS sync interval the scripted gPTP stack reports at.
const SYNC_INTERVAL_MS: u64 = 125;

/// `FaultEvent.source` of `N1`.
const N1: u16 = 1;

fn param(name: &str) -> u64 {
    let value = NODE_PARAMS
        .lines()
        .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':'))
        .unwrap_or_else(|| panic!("{name} is not in the parameter file"));
    value.trim().parse().expect("an integer")
}

fn config() -> TimeQualityConfig {
    TimeQualityConfig {
        max_offset: Duration::from_nanos(param("max_offset_ns")),
        sync_timeout: Duration::from_millis(param("sync_timeout_ms")),
    }
}

fn bound_ns() -> i64 {
    i64::try_from(param("max_offset_ns")).expect("an offset")
}

const fn locked(offset_ns: i64) -> SyncReport {
    SyncReport {
        synchronized: true,
        offset_ns,
    }
}

const UNLOCKED: SyncReport = SyncReport {
    synchronized: false,
    offset_ns: 0,
};

/// The gPTP stack: `report` every sync interval from `from` (ms) up to, not
/// including, `to`.
fn reporting(
    mut script: Script<(Instant, SyncReport)>,
    from: u64,
    to: u64,
    report: SyncReport,
) -> Script<(Instant, SyncReport)> {
    for t in (from..to).step_by(usize::try_from(SYNC_INTERVAL_MS).expect("an interval")) {
        script = script.at(millis(t), (millis(t), report));
    }
    script
}

const fn reason_name(time_base: TimeBase) -> &'static str {
    match time_base {
        TimeBase::Valid => "valid",
        TimeBase::Invalid(Invalidity::NoReport) => "invalid no_report",
        TimeBase::Invalid(Invalidity::NotSynchronized) => "invalid not_synchronized",
        TimeBase::Invalid(Invalidity::OffsetOutOfBound) => "invalid offset_out_of_bound",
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

/// `N12`, then `N1` scripted as the relay of its fault (B15), then `N8`.
struct TimeChain {
    n12: TimeQualityMonitor,
    n8: FaultManager,
}

struct ChainOutput {
    time_base: TimeBase,
    fault: Option<FaultCode>,
    raised: Option<FaultCode>,
    relayed: Option<FaultCode>,
    verdict: Option<(Severity, FaultCode)>,
}

impl StepNode for TimeChain {
    type Input = TimeQualityInput;
    type Output = ChainOutput;

    fn step(&mut self, input: &TimeQualityInput, now: Instant) -> ChainOutput {
        let n12 = self.n12.step(input, now);
        // The scripted N1 reports the code the status carries, once per
        // transition.
        let relayed = n12.raised;
        let mut faults = FaultManagerInput::default();
        faults.reports[0] = relayed.map(|code| FaultReport {
            source: N1,
            code: code.as_u32(),
        });
        let n8 = self.n8.step(&faults, now);
        ChainOutput {
            time_base: n12.time_base,
            fault: n12.fault,
            raised: n12.raised,
            relayed,
            verdict: n8.changed.then_some((n8.verdict.severity, n8.verdict.code)),
        }
    }
}

struct TimeRig {
    sync: Script<(Instant, SyncReport)>,
    last: Option<TimeBase>,
}

impl Rig for TimeRig {
    type Node = TimeChain;

    fn inputs(&mut self, now: Instant, _trace: &mut Trace) -> TimeQualityInput {
        let mut reports = None;
        for (at, report) in self.sync.due(now) {
            reports = Some(SyncReports::with(reports, *at, *report));
        }
        TimeQualityInput { reports }
    }

    fn outputs(&mut self, now: Instant, output: &ChainOutput, trace: &mut Trace) {
        if self.last != Some(output.time_base) {
            let fault = output.fault.map_or("NONE", FaultCode::name);
            trace.record(
                now,
                "N12",
                &format!("{} fault={fault}", reason_name(output.time_base)),
            );
            self.last = Some(output.time_base);
        }
        if let Some(code) = output.raised {
            trace.record(now, "N12", &format!("raised {}", code.name()));
        }
        if let Some(code) = output.relayed {
            trace.record(now, "N1", &format!("fault {}", code.name()));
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

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn run(sync: Script<(Instant, SyncReport)>, end: Instant) -> Trace {
    let mut rig = TimeRig { sync, last: None };
    let mut node = TimeChain {
        n12: TimeQualityMonitor::new(config()),
        n8: FaultManager::default(),
    };
    let mut runner = Runner::new(TICK);
    runner.run_until(&mut rig, &mut node, end);
    runner.trace().clone()
}

fn events(trace: &Trace, source: &str) -> Vec<String> {
    trace
        .from_source(source)
        .map(|line| format!("{} {}", format_millis(line.at).trim(), line.event))
        .collect()
}

/// Boot unlocked, lock at the bound, then an offset one nanosecond beyond
/// it, relock at minus the bound, a lost sync, relock and silence.
#[test]
fn valid_on_lock_invalid_on_offset_or_lost_sync_each_raised() {
    let bound = bound_ns();
    let mut sync = Script::new();
    sync = reporting(sync, 1_000, 3_000, UNLOCKED);
    sync = reporting(sync, 3_000, 5_000, locked(bound));
    sync = reporting(sync, 5_000, 6_000, locked(bound + 1));
    sync = reporting(sync, 6_000, 8_000, locked(-bound));
    sync = reporting(sync, 8_000, 9_000, UNLOCKED);
    sync = reporting(sync, 9_000, 11_000, locked(0));
    let trace = run(sync, millis(13_000));

    assert_eq!(
        events(&trace, "N12"),
        [
            "0.000 invalid no_report fault=NONE",
            "1000.000 invalid not_synchronized fault=NONE",
            "4000.000 valid fault=NONE",
            "5000.000 invalid offset_out_of_bound fault=TIME_BASE_INVALID",
            "5000.000 raised TIME_BASE_INVALID",
            "7000.000 valid fault=NONE",
            "8000.000 invalid not_synchronized fault=TIME_BASE_INVALID",
            "8000.000 raised TIME_BASE_INVALID",
            "10000.000 valid fault=NONE",
            "12000.000 invalid no_report fault=TIME_BASE_INVALID",
            "12000.000 raised TIME_BASE_INVALID",
        ]
    );
    let verdict = trace.first("N8", "verdict").expect("a verdict");
    assert_eq!(verdict.at, millis(5_000));
    assert_eq!(verdict.event, "verdict DEGRADE TIME_BASE_INVALID");
    assert_golden(&trace, &golden("time_quality.trace"));
}

#[test]
fn locking_at_boot_raises_nothing() {
    let mut sync = Script::new();
    sync = reporting(sync, 0, 4_000, UNLOCKED);
    sync = reporting(sync, 4_000, 6_000, locked(2 * bound_ns()));
    let trace = run(sync, millis(8_000));
    assert!(trace.first("N12", "valid").is_none());
    assert!(trace.first("N12", "raised").is_none());
    assert!(trace.first("N8", "verdict").is_none());
}

/// A3 is the 1 Hz edge of the harness's input table, and the reasons are
/// the message's constants in order.
#[test]
fn the_status_matches_the_edge_and_the_message() {
    let a3 = inputs_of("N1")
        .find(|spec| spec.edge == "A3")
        .expect("A3 in the input table");
    assert_eq!(a3.rate, si_platform_host::harness::Rate::Periodic(TICK));
    let reasons: Vec<_> = TIME_BASE_STATUS_MSG
        .lines()
        .filter_map(|line| line.strip_prefix("uint8 REASON_"))
        .collect();
    assert_eq!(
        reasons,
        [
            "NONE = 0",
            "NO_REPORT = 1",
            "NOT_SYNCHRONIZED = 2",
            "OFFSET_OUT_OF_BOUND = 3"
        ]
    );
}
