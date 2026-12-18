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

//! The synthetic load of a partition that has no node yet, and the
//! priority-order check of the loads' trace (docs/WP0-WP3-SafetyFloor.md
//! section 2.1; design V1.0 sections 9.1 and 9.3 risk 3).
//!
//! A load is a periodic callback that stays busy for a set time. An overrun
//! load stays busy for a longer time on every n-th activation, the stand-in
//! for an `I10` MPC overrun until `I10` runs in P3.
//!
//! The check reads the loads' start and end events in the order they were
//! recorded on one core. A callback that starts while a callback of a less
//! urgent band is open preempted it; any other overlap is an inversion.

use core::time::Duration;

use si_hal::Instant;

use crate::StepNode;

/// Busy time of a load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadConfig {
    /// Busy time of an ordinary activation.
    pub busy: Duration,
    /// Every this many activations overrun; 0 never.
    pub overrun_every: u32,
    /// Busy time of an overrunning activation.
    pub overrun: Duration,
}

/// The load of one partition: the busy time of each activation.
#[derive(Clone, Debug)]
pub struct SyntheticLoad {
    config: LoadConfig,
    activation: u32,
}

impl SyntheticLoad {
    /// A load with `config`, before its first activation.
    #[must_use]
    pub const fn new(config: LoadConfig) -> Self {
        Self {
            config,
            activation: 0,
        }
    }
}

impl StepNode for SyntheticLoad {
    type Input = ();
    type Output = Duration;

    fn step(&mut self, (): &(), _now: Instant) -> Duration {
        self.activation = self.activation.wrapping_add(1);
        let every = self.config.overrun_every;
        if every != 0 && self.activation % every == 0 {
            self.config.overrun
        } else {
            self.config.busy
        }
    }
}

/// Most loads one trace holds.
pub const MAX_LOADS: usize = 8;

/// A load's edge in the trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The callback started.
    Start,
    /// The callback returned.
    End,
}

/// One recorded event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    /// Index of the load, below [`MAX_LOADS`].
    pub load: u8,
    /// Start or end.
    pub edge: Edge,
    /// When, in microseconds of the image's clock.
    pub at_us: u64,
}

/// What the trace shows of one load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// Callbacks started.
    pub activations: u32,
    /// Times a more urgent band started while this callback was open.
    pub preempted: u32,
    /// Shortest time between two starts, microseconds.
    pub min_period_us: u64,
    /// Longest time between two starts, microseconds.
    pub max_period_us: u64,
    /// Sum of the times between starts, microseconds.
    pub period_sum_us: u64,
    last_start_us: Option<u64>,
}

impl LoadReport {
    /// Mean time between two starts, microseconds; 0 with fewer than two.
    #[must_use]
    pub fn mean_period_us(&self) -> u64 {
        match self.activations {
            0 | 1 => 0,
            n => self.period_sum_us / u64::from(n - 1),
        }
    }
}

/// The verdict of the priority-order check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TraceReport {
    /// Per load, by index.
    pub loads: [LoadReport; MAX_LOADS],
    /// Events where a band ran while a callback of an equally or more urgent
    /// band was open: a start under it, or an end out of nesting order.
    pub inversions: u32,
    /// Events naming a load outside the band table.
    pub unknown: u32,
}

/// Check the priority order of a trace. `bands[load]` is the band of each
/// load, 0 the most urgent (P0).
#[must_use]
pub fn check_priority_order(bands: &[u8], events: impl IntoIterator<Item = Event>) -> TraceReport {
    let mut report = TraceReport::default();
    let mut open = [0u8; MAX_LOADS];
    let mut depth = 0usize;
    for event in events {
        let load = usize::from(event.load);
        let Some(&band) = bands.get(load).filter(|_| load < MAX_LOADS) else {
            report.unknown += 1;
            continue;
        };
        match event.edge {
            Edge::Start => {
                if let Some(&top) = open[..depth].last() {
                    if band < bands[usize::from(top)] {
                        report.loads[usize::from(top)].preempted += 1;
                    } else {
                        report.inversions += 1;
                    }
                }
                if depth < MAX_LOADS {
                    open[depth] = event.load;
                    depth += 1;
                }
                let entry = &mut report.loads[load];
                if let Some(last) = entry.last_start_us {
                    let gap = event.at_us.saturating_sub(last);
                    entry.min_period_us = if entry.activations > 1 {
                        entry.min_period_us.min(gap)
                    } else {
                        gap
                    };
                    entry.max_period_us = entry.max_period_us.max(gap);
                    entry.period_sum_us += gap;
                }
                entry.last_start_us = Some(event.at_us);
                entry.activations += 1;
            }
            Edge::End => match open[..depth].iter().rposition(|&l| l == event.load) {
                Some(at) => {
                    if at + 1 != depth {
                        report.inversions += 1;
                    }
                    open.copy_within(at + 1..depth, at);
                    depth -= 1;
                }
                None => report.unknown += 1,
            },
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const BANDS: [u8; 3] = [0, 1, 3];

    fn ev(load: u8, edge: Edge, at_us: u64) -> Event {
        Event { load, edge, at_us }
    }

    #[test]
    fn a_load_overruns_on_every_nth_activation() {
        let mut load = SyntheticLoad::new(LoadConfig {
            busy: Duration::from_millis(1),
            overrun_every: 3,
            overrun: Duration::from_millis(90),
        });
        let busy: [Duration; 6] = core::array::from_fn(|_| load.step(&(), Instant::default()));
        assert_eq!(busy[2], Duration::from_millis(90));
        assert_eq!(busy[5], Duration::from_millis(90));
        assert_eq!(busy[0], Duration::from_millis(1));
        assert_eq!(busy[4], Duration::from_millis(1));
    }

    #[test]
    fn a_load_without_overrun_keeps_its_busy_time() {
        let mut load = SyntheticLoad::new(LoadConfig {
            busy: Duration::from_millis(2),
            overrun_every: 0,
            overrun: Duration::from_millis(50),
        });
        for _ in 0..10 {
            assert_eq!(load.step(&(), Instant::default()), Duration::from_millis(2));
        }
    }

    #[test]
    fn a_more_urgent_band_preempting_is_counted_not_an_inversion() {
        let report = check_priority_order(
            &BANDS,
            [
                ev(2, Edge::Start, 0),
                ev(0, Edge::Start, 100),
                ev(0, Edge::End, 200),
                ev(1, Edge::Start, 300),
                ev(1, Edge::End, 400),
                ev(2, Edge::End, 500),
            ],
        );
        assert_eq!(report.inversions, 0);
        assert_eq!(report.loads[2].preempted, 2);
        assert_eq!(report.loads[0].activations, 1);
    }

    #[test]
    fn a_less_urgent_band_starting_inside_is_an_inversion() {
        let report = check_priority_order(
            &BANDS,
            [
                ev(0, Edge::Start, 0),
                ev(2, Edge::Start, 100),
                ev(2, Edge::End, 200),
                ev(0, Edge::End, 300),
            ],
        );
        assert_eq!(report.inversions, 1);
        assert_eq!(report.loads[0].preempted, 0);
    }

    #[test]
    fn an_end_out_of_nesting_order_is_an_inversion() {
        let report = check_priority_order(
            &BANDS,
            [
                ev(2, Edge::Start, 0),
                ev(0, Edge::Start, 100),
                ev(2, Edge::End, 200),
                ev(0, Edge::End, 300),
            ],
        );
        assert_eq!(report.inversions, 1);
    }

    #[test]
    fn the_same_band_overlapping_is_an_inversion() {
        let report = check_priority_order(
            &[3, 3],
            [
                ev(0, Edge::Start, 0),
                ev(1, Edge::Start, 100),
                ev(1, Edge::End, 200),
                ev(0, Edge::End, 300),
            ],
        );
        assert_eq!(report.inversions, 1);
    }

    #[test]
    fn periods_are_recorded_between_starts() {
        let report = check_priority_order(
            &BANDS,
            [
                ev(0, Edge::Start, 0),
                ev(0, Edge::End, 10),
                ev(0, Edge::Start, 10_000),
                ev(0, Edge::End, 10_010),
                ev(0, Edge::Start, 22_000),
                ev(0, Edge::End, 22_010),
            ],
        );
        let p0 = report.loads[0];
        assert_eq!(p0.activations, 3);
        assert_eq!(p0.min_period_us, 10_000);
        assert_eq!(p0.max_period_us, 12_000);
        assert_eq!(p0.mean_period_us(), 11_000);
    }

    #[test]
    fn an_unknown_load_is_counted_and_skipped() {
        let report = check_priority_order(&BANDS, [ev(7, Edge::Start, 0), ev(0, Edge::End, 1)]);
        assert_eq!(report.unknown, 2);
        assert_eq!(report.inversions, 0);
    }
}
