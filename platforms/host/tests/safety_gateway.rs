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

//! The acceptance tests of `N1` `si_safety_gateway` (issue #25,
//! WP0-WP3-SafetyFloor.md section 3): every row of the design V1.0 section
//! 8.4 threat table on every section 8.1 interface, the age limit at its
//! boundary, and an invalid time base, each to `N1`'s events.
//!
//! Each run publishes one interface for a few seconds with the harness's
//! publisher and passes every delivery through the model of nano-ros's
//! companion frame check ([`E2eCheck`]) at the bringup's Data ID and the
//! subscribers' age limit. Every frame the check does not pass is copied, as
//! the image's fault sink does, into a queue of `MAX_VERDICTS` that drops the
//! newest when full; `N1` drains it every 10 ms, its P0 period. A threat is
//! reported when every frame it touches raised exactly one `E2E_VERIFY_FAIL`,
//! and an intact stream raises none.

extern crate alloc;

use alloc::collections::VecDeque;
use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::safety_gateway::{
    E2eVerdict, GatewayInput, Judgement, MAX_VERDICTS, Refusal, SafetyGateway, TimeBaseReport,
    VerdictKind, Verdicts,
};
use si_platform_host::harness::{
    Direction, E2eCheck, E2eConfig, E2eInterface, Fault, Publisher, Rejection, after, millis,
};

/// When the threat starts: a frame time of every row, after at least two
/// intact frames.
const FROM_MS: u64 = 1_000;

/// Past the threat window and the slowest row's age limit.
const HORIZON_MS: u64 = 4_000;

/// `N1`'s drain period, the `drain` path of its contract.
const DRAIN: Duration = Duration::from_millis(10);

fn ingress() -> Vec<&'static E2eInterface> {
    E2eConfig::bringup().rows(Direction::HpcToIsland).collect()
}

fn period(row: &E2eInterface) -> Duration {
    row.period.expect("a section 8.1 row has a period")
}

fn two_frames(row: &E2eInterface) -> Instant {
    after(millis(FROM_MS), period(row) + period(row) / 2)
}

/// The verdict the transport hands the fault sink for a frame `check`
/// rejected.
fn verdict(data_id: u16, rejection: Rejection) -> E2eVerdict {
    let kind = match rejection {
        Rejection::Corrupted => VerdictKind::Refused(Refusal::CrcMismatch),
        Rejection::WrongDataId { carried } => {
            VerdictKind::Refused(Refusal::WrongDataId { carried })
        }
        Rejection::Repeated => VerdictKind::Judged(Judgement {
            repeated: true,
            withheld: true,
            ..Judgement::default()
        }),
        Rejection::Lost { missing } => VerdictKind::Judged(Judgement {
            lost: missing,
            ..Judgement::default()
        }),
        Rejection::Stale { age } => VerdictKind::Judged(Judgement {
            late: true,
            age_ms: u32::try_from(age.as_millis()).ok(),
            withheld: true,
            ..Judgement::default()
        }),
    };
    E2eVerdict {
        data_id,
        kind,
        refused: 0,
        reported: 0,
    }
}

/// The image's fault sink and `N1`'s drain.
struct Reporter {
    queue: VecDeque<E2eVerdict>,
    dropped: u32,
    gateway: SafetyGateway,
    next_drain: Instant,
    time_base: Option<TimeBaseReport>,
    faults: Vec<FaultCode>,
}

impl Reporter {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            dropped: 0,
            gateway: SafetyGateway::new(),
            next_drain: Instant::from_nanos(0),
            time_base: None,
            faults: Vec::new(),
        }
    }

    /// The sink: one copy, or one more dropped when the queue is full.
    fn sink(&mut self, verdict: E2eVerdict) {
        if self.queue.len() < MAX_VERDICTS {
            self.queue.push_back(verdict);
        } else {
            self.dropped = self.dropped.wrapping_add(1);
        }
    }

    /// Every drain due up to `now`.
    fn run_until(&mut self, now: Instant) {
        while self.next_drain <= now {
            let at = self.next_drain;
            let mut verdicts = Verdicts::new();
            while !verdicts.is_full() {
                let Some(verdict) = self.queue.pop_front() else {
                    break;
                };
                verdicts.push(verdict).expect("room");
            }
            let input = GatewayInput {
                time_base: self.time_base.take(),
                verdicts,
                dropped: self.dropped,
            };
            self.faults.extend(self.gateway.step(&input, at).faults());
            self.next_drain = after(at, DRAIN);
        }
    }
}

/// Publish `row` with `fault` from `FROM_MS` until `until`: every rejection
/// the check reached, and every fault `N1` raised.
fn run(
    row: &E2eInterface,
    fault: Option<(Fault, Option<Instant>)>,
) -> (Vec<Rejection>, Vec<FaultCode>) {
    let config = E2eConfig::bringup();
    let mut publisher = Publisher::new(&row.topic, period(row), |_, _| ())
        .with_data_id(config.carried_data_id(row));
    if let Some((fault, until)) = fault {
        publisher.inject(fault, millis(FROM_MS), until);
    }
    let mut check = E2eCheck::new(row);
    let mut reporter = Reporter::new();
    let mut rejections = Vec::new();
    let mut deliveries = publisher.due(millis(HORIZON_MS));
    deliveries.sort_by_key(|delivery| delivery.at);
    for delivery in &deliveries {
        reporter.run_until(delivery.at);
        if let Err(rejection) = check.check(delivery) {
            rejections.push(rejection);
            reporter.sink(verdict(row.data_id, rejection));
        }
    }
    reporter.run_until(after(millis(HORIZON_MS), DRAIN));
    (rejections, reporter.faults)
}

/// Every rejection raised exactly one `E2E_VERIFY_FAIL`, nothing else was
/// raised, and the threat was seen at all.
fn assert_reported(row: &E2eInterface, fault: Fault, until: Option<Instant>) {
    let (rejections, faults) = run(row, Some((fault, until)));
    assert!(
        !rejections.is_empty(),
        "{} {fault:?}: not detected",
        row.topic
    );
    assert_eq!(
        faults,
        vec![FaultCode::E2eVerifyFail; rejections.len()],
        "{} {fault:?}: {rejections:?}",
        row.topic
    );
}

#[test]
fn an_intact_stream_raises_nothing_on_every_interface() {
    for row in ingress() {
        let (rejections, faults) = run(row, None);
        assert_eq!(rejections, vec![], "{}", row.topic);
        assert_eq!(faults, vec![], "{}", row.topic);
    }
}

/// Corruption, truncation (a refused frame), repetition, reordering, loss,
/// masquerade and wrong interface (the Data ID), each on every interface.
#[test]
fn every_threat_is_one_event_per_frame_it_touches_on_every_interface() {
    for row in ingress() {
        let window = Some(two_frames(row));
        assert_reported(row, Fault::Corrupt, window);
        assert_reported(row, Fault::Repeat, window);
        assert_reported(row, Fault::Freeze, window);
        assert_reported(row, Fault::Drop, window);
        let reorder = period(row) + period(row) / 2;
        assert_reported(
            row,
            Fault::Delay(reorder),
            Some(after(millis(FROM_MS), period(row) / 2)),
        );
        let foreign = E2eConfig::bringup()
            .interfaces()
            .iter()
            .find(|other| other.data_id != row.data_id)
            .expect("more than one interface")
            .data_id;
        assert_reported(row, Fault::Foreign(foreign), window);
    }
}

/// The age limit at its boundary, on every interface a node subscribes: a
/// frame delayed by exactly the limit raises nothing, one a millisecond
/// later raises one event per frame.
#[test]
fn the_age_limit_holds_at_its_boundary() {
    let aged: Vec<_> = ingress()
        .into_iter()
        .filter_map(|row| row.age_limit.map(|limit| (row, limit)))
        .collect();
    assert_ne!(aged.len(), 0);
    for (row, limit) in aged {
        let (rejections, faults) = run(row, Some((Fault::Delay(limit), None)));
        assert_eq!((rejections.len(), faults.len()), (0, 0), "{}", row.topic);
        let late = limit + Duration::from_millis(1);
        let (rejections, faults) = run(row, Some((Fault::Delay(late), None)));
        assert!(
            !rejections.is_empty()
                && rejections
                    .iter()
                    .all(|r| *r == Rejection::Stale { age: late }),
            "{}: {rejections:?}",
            row.topic
        );
        assert_eq!(faults, vec![FaultCode::E2eVerifyFail; rejections.len()]);
    }
}

/// A burst past the queue within one drain: every verdict the queue holds is
/// one event, and those it dropped are one more, never none.
#[test]
fn a_burst_past_the_queue_is_still_reported() {
    let mut reporter = Reporter::new();
    reporter.run_until(millis(0));
    let burst = MAX_VERDICTS + 9;
    for _ in 0..burst {
        reporter.sink(verdict(0x03, Rejection::Corrupted));
    }
    reporter.run_until(millis(10));
    assert_eq!(
        reporter.faults,
        vec![FaultCode::E2eVerifyFail; MAX_VERDICTS + 1]
    );
    reporter.run_until(millis(50));
    assert_eq!(reporter.faults.len(), MAX_VERDICTS + 1, "nothing more");
}

/// `N12` invalid: `TIME_BASE_INVALID` is relayed, the ages are not trusted,
/// and a late frame is still one event.
#[test]
fn an_invalid_time_base_is_relayed_and_ages_are_not_trusted() {
    let mut reporter = Reporter::new();
    reporter.time_base = Some(TimeBaseReport {
        valid: true,
        fault_code: 0,
    });
    reporter.run_until(millis(0));
    assert!(reporter.gateway.ages_trusted());
    reporter.time_base = Some(TimeBaseReport {
        valid: false,
        fault_code: FaultCode::TimeBaseInvalid.as_u32(),
    });
    reporter.sink(verdict(
        0x03,
        Rejection::Stale {
            age: Duration::from_millis(21),
        },
    ));
    reporter.run_until(millis(10));
    assert!(!reporter.gateway.ages_trusted());
    assert_eq!(
        reporter.faults,
        vec![FaultCode::TimeBaseInvalid, FaultCode::E2eVerifyFail]
    );
}
