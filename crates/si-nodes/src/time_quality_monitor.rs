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

//! `N12` `si_time_quality_monitor`: time-base validity (design V1.0 section
//! 6.1, WP0-WP3-SafetyFloor.md section 3).
//!
//! The node reads the gPTP sync reports (A2) and declares the time base valid
//! or invalid to `N1` (A3, 1 Hz): a lost or degraded time base invalidates
//! every age check `N1` makes.
//!
//! - **Valid** when a report arrived less than the sync timeout ago and every
//!   report since the previous step said synchronised, with an offset from
//!   the grandmaster within the bound. Lock is enough: no qualification
//!   window.
//! - **Invalid** otherwise, for the first reason of [`Invalidity`] that
//!   holds. One report out of lock or out of bound between two steps is
//!   enough, even when the newest is good again.
//! - **Fault.** `TIME_BASE_INVALID` holds while the time base is invalid
//!   after it was valid once, and is raised on the step of the transition. A
//!   time base still locking at boot is not a fault. `N1` reports the code to
//!   `N8` (B15, [`FaultCode::reporter`]).

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;

use crate::StepNode;

/// The node's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeQualityConfig {
    /// The largest offset from the grandmaster, either sign, of a valid time
    /// base.
    pub max_offset: Duration,
    /// Silence of the sync reports that counts as a lost sync. Zero never
    /// validates.
    pub sync_timeout: Duration,
}

/// One gPTP sync report (A2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncReport {
    /// The gPTP port is synchronised to a grandmaster.
    pub synchronized: bool,
    /// The offset of the local clock from the grandmaster.
    pub offset_ns: i64,
}

/// The sync reports that arrived between two steps, folded so that the
/// package keeps a fixed size however many arrive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncReports {
    newest_at: Instant,
    all_synchronized: bool,
    max_abs_offset_ns: u64,
}

impl SyncReports {
    /// The first report since the previous step, arrived at `at`.
    #[must_use]
    pub const fn new(at: Instant, report: SyncReport) -> Self {
        Self {
            newest_at: at,
            all_synchronized: report.synchronized,
            max_abs_offset_ns: report.offset_ns.unsigned_abs(),
        }
    }

    /// One more report, arrived at `at`.
    pub fn add(&mut self, at: Instant, report: SyncReport) {
        self.newest_at = self.newest_at.max(at);
        self.all_synchronized &= report.synchronized;
        self.max_abs_offset_ns = self.max_abs_offset_ns.max(report.offset_ns.unsigned_abs());
    }

    /// `reports` with one more report, arrived at `at`.
    #[must_use]
    pub fn with(reports: Option<Self>, at: Instant, report: SyncReport) -> Self {
        match reports {
            Some(mut reports) => {
                reports.add(at, report);
                reports
            }
            None => Self::new(at, report),
        }
    }
}

/// What one step reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeQualityInput {
    /// The reports since the previous step, if any arrived.
    pub reports: Option<SyncReports>,
}

/// Why the time base is invalid, most fundamental first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Invalidity {
    /// No report within the sync timeout, or none since boot.
    NoReport,
    /// A report said the port is not synchronised.
    NotSynchronized,
    /// A report's offset is beyond the bound.
    OffsetOutOfBound,
}

/// The node's verdict on the time base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeBase {
    /// Fit for age checks.
    Valid,
    /// Not fit for age checks.
    Invalid(Invalidity),
}

impl TimeBase {
    /// True when the time base is valid.
    #[must_use]
    pub const fn is_valid(self) -> bool {
        matches!(self, Self::Valid)
    }
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeQualityOutput {
    /// The verdict, published every step (A3).
    pub time_base: TimeBase,
    /// `TIME_BASE_INVALID` while the time base is invalid after it was valid.
    pub fault: Option<FaultCode>,
    /// `TIME_BASE_INVALID` on the step of the transition only.
    pub raised: Option<FaultCode>,
}

/// The `N12` logic.
#[derive(Clone, Debug)]
pub struct TimeQualityMonitor {
    config: TimeQualityConfig,
    newest_report: Option<Instant>,
    reports_verdict: TimeBase,
    time_base: TimeBase,
    ever_valid: bool,
}

impl TimeQualityMonitor {
    /// The node at boot.
    #[must_use]
    pub const fn new(config: TimeQualityConfig) -> Self {
        Self {
            config,
            newest_report: None,
            reports_verdict: TimeBase::Invalid(Invalidity::NoReport),
            time_base: TimeBase::Invalid(Invalidity::NoReport),
            ever_valid: false,
        }
    }

    /// The verdict after the last step.
    #[must_use]
    pub const fn time_base(&self) -> TimeBase {
        self.time_base
    }

    fn judge(&self, reports: &SyncReports) -> TimeBase {
        if !reports.all_synchronized {
            TimeBase::Invalid(Invalidity::NotSynchronized)
        } else if u128::from(reports.max_abs_offset_ns) > self.config.max_offset.as_nanos() {
            TimeBase::Invalid(Invalidity::OffsetOutOfBound)
        } else {
            TimeBase::Valid
        }
    }

    fn reporting(&self, now: Instant) -> bool {
        self.newest_report.is_some_and(|at| {
            let silence = now.checked_nanos_since(at).unwrap_or(0);
            u128::from(silence) < self.config.sync_timeout.as_nanos()
        })
    }
}

impl StepNode for TimeQualityMonitor {
    type Input = TimeQualityInput;
    type Output = TimeQualityOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        if let Some(reports) = &input.reports {
            self.newest_report = Some(
                self.newest_report
                    .map_or(reports.newest_at, |at| at.max(reports.newest_at)),
            );
            self.reports_verdict = self.judge(reports);
        }
        let before = self.time_base;
        self.time_base = if self.reporting(now) {
            self.reports_verdict
        } else {
            TimeBase::Invalid(Invalidity::NoReport)
        };
        let lost = self.ever_valid && !self.time_base.is_valid();
        let raised = (lost && before.is_valid()).then_some(FaultCode::TimeBaseInvalid);
        self.ever_valid |= self.time_base.is_valid();
        TimeQualityOutput {
            time_base: self.time_base,
            fault: lost.then_some(FaultCode::TimeBaseInvalid),
            raised,
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::vec::Vec;
    use core::time::Duration;

    use si_core::FaultCode;
    use si_hal::Instant;

    use super::{
        Invalidity, SyncReport, SyncReports, TimeBase, TimeQualityConfig, TimeQualityInput,
        TimeQualityMonitor, TimeQualityOutput,
    };
    use crate::StepNode;

    const fn ms(ms: u64) -> Instant {
        Instant::from_nanos(ms * 1_000_000)
    }

    /// Test values: a 100 us bound and the 802.1AS sync receipt timeout of
    /// three 125 ms sync intervals.
    const CONFIG: TimeQualityConfig = TimeQualityConfig {
        max_offset: Duration::from_micros(100),
        sync_timeout: Duration::from_millis(375),
    };

    const BOUND_NS: i64 = 100_000;

    const LOCKED: SyncReport = SyncReport {
        synchronized: true,
        offset_ns: 40,
    };

    const UNLOCKED: SyncReport = SyncReport {
        synchronized: false,
        offset_ns: 0,
    };

    const fn offset(offset_ns: i64) -> SyncReport {
        SyncReport {
            synchronized: true,
            offset_ns,
        }
    }

    /// Steps the node once a second, with sync reports every 125 ms that
    /// the test can change or silence.
    struct Bench {
        node: TimeQualityMonitor,
        outputs: Vec<(Instant, TimeQualityOutput)>,
    }

    impl Bench {
        fn new() -> Self {
            Self::with(CONFIG)
        }

        fn with(config: TimeQualityConfig) -> Self {
            Self {
                node: TimeQualityMonitor::new(config),
                outputs: Vec::new(),
            }
        }

        /// One step at `at` (ms) after the reports `(ms, report)`.
        fn step(&mut self, at: u64, reports: &[(u64, SyncReport)]) -> TimeQualityOutput {
            let mut folded = None;
            for (t, report) in reports {
                folded = Some(SyncReports::with(folded, ms(*t), *report));
            }
            let output = self
                .node
                .step(&TimeQualityInput { reports: folded }, ms(at));
            self.outputs.push((ms(at), output));
            output
        }

        /// The step at `at` (ms) after a second of `report` every 125 ms.
        fn second(&mut self, at: u64, report: SyncReport) -> TimeQualityOutput {
            let reports: Vec<_> = (1..=8).map(|i| (at - 1_000 + i * 125, report)).collect();
            self.step(at, &reports)
        }

        fn raised(&self) -> Vec<Instant> {
            self.outputs
                .iter()
                .filter(|(_, output)| output.raised.is_some())
                .map(|(at, _)| *at)
                .collect()
        }

        /// Locked from boot, valid at 1 s.
        fn valid() -> Self {
            let mut bench = Self::new();
            assert_eq!(bench.second(1_000, LOCKED).time_base, TimeBase::Valid);
            bench
        }
    }

    #[test]
    fn invalid_at_boot_without_a_fault() {
        let mut bench = Bench::new();
        let output = bench.step(0, &[]);
        assert_eq!(output.time_base, TimeBase::Invalid(Invalidity::NoReport));
        assert_eq!(output.fault, None);
        assert_eq!(output.raised, None);
    }

    #[test]
    fn valid_on_lock() {
        let mut bench = Bench::new();
        bench.step(0, &[]);
        let output = bench.step(1_000, &[(900, LOCKED)]);
        assert_eq!(output.time_base, TimeBase::Valid);
        assert_eq!(output.fault, None);
        assert_eq!(bench.raised(), []);
    }

    #[test]
    fn still_locking_at_boot_is_not_a_fault() {
        let mut bench = Bench::new();
        for t in (1_000..=5_000).step_by(1_000) {
            let output = bench.second(t, UNLOCKED);
            assert_eq!(
                output.time_base,
                TimeBase::Invalid(Invalidity::NotSynchronized)
            );
            assert_eq!(output.fault, None);
        }
        bench.second(6_000, offset(2 * BOUND_NS));
        bench.step(7_000, &[]);
        assert_eq!(bench.raised(), []);
        assert_eq!(bench.second(8_000, LOCKED).time_base, TimeBase::Valid);
    }

    #[test]
    fn offset_at_its_bound_edge() {
        let mut bench = Bench::valid();
        assert_eq!(
            bench.second(2_000, offset(BOUND_NS)).time_base,
            TimeBase::Valid
        );
        assert_eq!(
            bench.second(3_000, offset(-BOUND_NS)).time_base,
            TimeBase::Valid
        );
        let output = bench.second(4_000, offset(BOUND_NS + 1));
        assert_eq!(
            output.time_base,
            TimeBase::Invalid(Invalidity::OffsetOutOfBound)
        );
        assert_eq!(output.raised, Some(FaultCode::TimeBaseInvalid));
    }

    #[test]
    fn a_negative_offset_beyond_the_bound_is_invalid() {
        let mut bench = Bench::valid();
        let output = bench.second(2_000, offset(-BOUND_NS - 1));
        assert_eq!(
            output.time_base,
            TimeBase::Invalid(Invalidity::OffsetOutOfBound)
        );
        assert_eq!(output.fault, Some(FaultCode::TimeBaseInvalid));
    }

    #[test]
    fn one_report_beyond_the_bound_between_steps_is_enough() {
        let mut bench = Bench::valid();
        let output = bench.step(
            2_000,
            &[(1_125, LOCKED), (1_250, offset(i64::MIN)), (1_875, LOCKED)],
        );
        assert_eq!(
            output.time_base,
            TimeBase::Invalid(Invalidity::OffsetOutOfBound)
        );
    }

    #[test]
    fn invalid_when_the_sync_is_lost() {
        let mut bench = Bench::valid();
        let output = bench.step(
            2_000,
            &[(1_125, LOCKED), (1_250, UNLOCKED), (1_875, LOCKED)],
        );
        assert_eq!(
            output.time_base,
            TimeBase::Invalid(Invalidity::NotSynchronized)
        );
        assert_eq!(output.raised, Some(FaultCode::TimeBaseInvalid));
    }

    #[test]
    fn not_synchronized_comes_before_the_offset() {
        let mut bench = Bench::valid();
        let output = bench.step(2_000, &[(1_250, UNLOCKED), (1_875, offset(2 * BOUND_NS))]);
        assert_eq!(
            output.time_base,
            TimeBase::Invalid(Invalidity::NotSynchronized)
        );
    }

    #[test]
    fn report_silence_at_its_timeout_edge() {
        let mut bench = Bench::new();
        bench.step(0, &[(0, LOCKED)]);
        assert_eq!(
            bench.step(374, &[]).time_base,
            TimeBase::Valid,
            "a millisecond inside the timeout"
        );
        let output = bench.step(375, &[]);
        assert_eq!(output.time_base, TimeBase::Invalid(Invalidity::NoReport));
        assert_eq!(output.raised, Some(FaultCode::TimeBaseInvalid));
    }

    #[test]
    fn silent_reports_lose_the_sync() {
        let mut bench = Bench::valid();
        let output = bench.step(2_000, &[]);
        assert_eq!(output.time_base, TimeBase::Invalid(Invalidity::NoReport));
        assert_eq!(output.fault, Some(FaultCode::TimeBaseInvalid));
        assert_eq!(output.raised, Some(FaultCode::TimeBaseInvalid));
    }

    #[test]
    fn the_transition_is_raised_once_and_held_while_invalid() {
        let mut bench = Bench::valid();
        for t in (2_000..=5_000).step_by(1_000) {
            let output = bench.second(t, UNLOCKED);
            assert_eq!(output.fault, Some(FaultCode::TimeBaseInvalid));
        }
        bench.step(6_000, &[]);
        bench.second(7_000, offset(2 * BOUND_NS));
        assert_eq!(bench.raised(), [ms(2_000)]);
    }

    #[test]
    fn valid_again_on_relock_and_a_new_loss_is_raised_again() {
        let mut bench = Bench::valid();
        bench.second(2_000, UNLOCKED);
        let output = bench.second(3_000, LOCKED);
        assert_eq!(output.time_base, TimeBase::Valid);
        assert_eq!(output.fault, None);
        bench.second(4_000, offset(2 * BOUND_NS));
        assert_eq!(bench.raised(), [ms(2_000), ms(4_000)]);
    }

    #[test]
    fn a_step_without_reports_keeps_a_fresh_verdict() {
        let mut bench = Bench::new();
        bench.step(0, &[(0, offset(2 * BOUND_NS))]);
        assert_eq!(
            bench.step(100, &[]).time_base,
            TimeBase::Invalid(Invalidity::OffsetOutOfBound)
        );
        bench.step(200, &[(200, LOCKED)]);
        assert_eq!(bench.step(300, &[]).time_base, TimeBase::Valid);
    }

    #[test]
    fn a_zero_timeout_never_validates() {
        let mut bench = Bench::with(TimeQualityConfig {
            max_offset: Duration::from_secs(1),
            sync_timeout: Duration::ZERO,
        });
        for t in (1_000..=3_000).step_by(1_000) {
            assert_eq!(
                bench.second(t, LOCKED).time_base,
                TimeBase::Invalid(Invalidity::NoReport)
            );
        }
        assert_eq!(bench.raised(), []);
    }

    #[test]
    fn a_report_stamped_before_an_earlier_one_does_not_rewind_the_silence() {
        let mut bench = Bench::new();
        bench.step(1_000, &[(1_000, LOCKED)]);
        bench.step(1_100, &[(500, LOCKED)]);
        assert_eq!(bench.step(1_374, &[]).time_base, TimeBase::Valid);
    }
}
