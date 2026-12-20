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
//! boundary, and an invalid time base.
//!
//! Each run publishes one interface for a few seconds with the harness's
//! publisher, passes every delivery through the model of nano-ros's
//! validated subscription at the row's `max_latency`, and steps `N1` on the
//! verdict. A threat is handled when every frame it touches is rejected for
//! its reason with one `E2E_VERIFY_FAIL`, and every other frame is forwarded
//! with none.

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::safety_gateway::{
    Frame, GatewayInput, Ingress, Rejection, SafetyGateway, TimeBaseReport, Verdict,
};
use si_platform_host::harness::{
    Direction, E2eConfig, E2eInterface, Fault, Publisher, ValidatedSubscription, after, millis,
};

/// When the threat starts: a frame time of every row, after at least two
/// intact frames.
const FROM_MS: u64 = 1_000;

/// Past the threat window and the slowest row's age limit.
const HORIZON_MS: u64 = 4_000;

const VALID: TimeBaseReport = TimeBaseReport {
    valid: true,
    fault_code: 0,
};

fn ingress() -> Vec<(&'static E2eInterface, Ingress)> {
    E2eConfig::bringup()
        .rows(Direction::HpcToIsland)
        .map(|row| {
            let endpoint = row.gateway_endpoint.as_deref().expect("an N1 subscription");
            let ingress = Ingress::from_name(endpoint)
                .unwrap_or_else(|| panic!("{endpoint}: not a row of N1's step function"));
            (row, ingress)
        })
        .collect()
}

fn period(row: &E2eInterface) -> Duration {
    row.period.expect("a section 8.1 row has a period")
}

fn age_limit(row: &E2eInterface) -> Duration {
    row.age_limit.expect("a section 8.1 row has an age limit")
}

fn two_frames(row: &E2eInterface) -> Instant {
    after(millis(FROM_MS), period(row) + period(row) / 2)
}

/// What `N1` did with each frame, and every fault it raised.
struct Run {
    verdicts: Vec<Verdict>,
    faults: Vec<FaultCode>,
}

impl Run {
    fn rejections(&self) -> Vec<Rejection> {
        self.verdicts
            .iter()
            .filter_map(|verdict| match verdict {
                Verdict::Reject(_, why) => Some(*why),
                Verdict::Forward(_) => None,
            })
            .collect()
    }

    fn forwarded(&self) -> usize {
        self.verdicts
            .iter()
            .filter(|verdict| matches!(verdict, Verdict::Forward(_)))
            .count()
    }

    /// Every rejection raised exactly one `E2E_VERIFY_FAIL`, and nothing
    /// else was raised.
    fn assert_one_event_per_rejection(&self, topic: &str) {
        assert_eq!(
            self.faults,
            vec![FaultCode::E2eVerifyFail; self.rejections().len()],
            "{topic}"
        );
    }
}

/// Publish `row` with `fault` from `FROM_MS` until `until`, `N1` reading
/// every delivery under `time_base`; `well_formed` says whether a frame's
/// payload decodes.
fn outcomewith(
    (row, ingress): (&E2eInterface, Ingress),
    fault: Option<(Fault, Option<Instant>)>,
    time_base: TimeBaseReport,
    well_formed: impl Fn(Instant) -> bool,
) -> Run {
    let mut publisher = Publisher::new(&row.topic, period(row), |_, _| ());
    if let Some((fault, until)) = fault {
        publisher.inject(fault, millis(FROM_MS), until);
    }
    let mut subscription = ValidatedSubscription::new(row);
    let mut gateway = SafetyGateway::new();
    let mut faults = Vec::new();
    let output = gateway.step(
        &GatewayInput {
            time_base: Some(time_base),
            frame: None,
        },
        millis(0),
    );
    faults.extend(output.faults());
    let mut verdicts = Vec::new();
    for delivery in publisher.due(millis(HORIZON_MS)) {
        let frame = Frame {
            ingress,
            integrity: Some(subscription.receive(&delivery)),
            well_formed: well_formed(delivery.frame.stamp),
        };
        let output = gateway.step(
            &GatewayInput {
                time_base: None,
                frame: Some(frame),
            },
            delivery.at,
        );
        verdicts.extend(output.verdict);
        faults.extend(output.faults());
    }
    for verdict in &verdicts {
        let (Verdict::Forward(row) | Verdict::Reject(row, _)) = verdict;
        assert_eq!(*row, ingress);
    }
    Run { verdicts, faults }
}

fn run(row: (&E2eInterface, Ingress), fault: Option<(Fault, Option<Instant>)>) -> Run {
    outcomewith(row, fault, VALID, |_| true)
}

#[test]
fn every_section_8_1_row_is_a_row_of_n1() {
    assert_eq!(ingress().len(), Ingress::ALL.len());
}

#[test]
fn an_intact_stream_is_forwarded_on_every_interface() {
    for row in ingress() {
        let run = run(row, None);
        assert!(run.forwarded() > 2, "{}", row.0.topic);
        assert_eq!(run.rejections(), vec![], "{}", row.0.topic);
        assert_eq!(run.faults, vec![], "{}", row.0.topic);
    }
}

/// Threat: corruption (CRC).
#[test]
fn corruption_is_an_event_on_every_interface() {
    for row in ingress() {
        let run = run(row, Some((Fault::Corrupt, Some(two_frames(row.0)))));
        assert_eq!(
            run.rejections(),
            vec![Rejection::Corrupted; 2],
            "{}",
            row.0.topic
        );
        run.assert_one_event_per_rejection(&row.0.topic);
    }
}

/// Threat: truncation, malformed payload. Cut in transit, the CRC over the
/// received payload fails; sent malformed with a matching CRC, the payload
/// does not decode.
#[test]
fn truncation_is_an_event_on_every_interface() {
    for row in ingress() {
        let outcome = run(row, Some((Fault::Corrupt, Some(two_frames(row.0)))));
        assert_eq!(
            outcome.rejections(),
            vec![Rejection::Corrupted; 2],
            "{}",
            row.0.topic
        );

        let window = two_frames(row.0);
        let outcome = outcomewith(row, None, VALID, |stamp| {
            stamp < millis(FROM_MS) || stamp >= window
        });
        assert_eq!(
            outcome.rejections(),
            vec![Rejection::Malformed; 2],
            "{}",
            row.0.topic
        );
        outcome.assert_one_event_per_rejection(&row.0.topic);
    }
}

/// Threat: unintended repetition. A frame delivered twice, and a frozen
/// sender resending its last frame.
#[test]
fn repetition_is_an_event_on_every_interface() {
    for row in ingress() {
        let outcome = run(row, Some((Fault::Repeat, Some(two_frames(row.0)))));
        assert_eq!(
            outcome.rejections(),
            vec![Rejection::Repeated; 2],
            "{}",
            row.0.topic
        );
        outcome.assert_one_event_per_rejection(&row.0.topic);

        let outcome = run(row, Some((Fault::Freeze, Some(two_frames(row.0)))));
        assert_eq!(
            outcome.rejections()[..2],
            [Rejection::Repeated; 2],
            "{}",
            row.0.topic
        );
        outcome.assert_one_event_per_rejection(&row.0.topic);
    }
}

/// Threat: incorrect sequence, reordering. A frame delayed by one and a half
/// periods arrives after its successor.
#[test]
fn reordering_is_an_event_on_every_interface() {
    for row in ingress() {
        let delay = period(row.0) + period(row.0) / 2;
        let until = Some(after(millis(FROM_MS), period(row.0) / 2));
        let run = run(row, Some((Fault::Delay(delay), until)));
        assert_eq!(
            run.rejections(),
            vec![Rejection::Lost { missing: 1 }, Rejection::Repeated],
            "{}",
            row.0.topic
        );
        run.assert_one_event_per_rejection(&row.0.topic);
    }
}

/// Threat: loss.
#[test]
fn loss_is_an_event_on_every_interface() {
    for row in ingress() {
        let run = run(row, Some((Fault::Drop, Some(two_frames(row.0)))));
        assert_eq!(
            run.rejections(),
            vec![Rejection::Lost { missing: 2 }],
            "{}",
            row.0.topic
        );
        run.assert_one_event_per_rejection(&row.0.topic);
    }
}

/// Threat: unacceptable delay, staleness, at the boundary of each row's age
/// limit: a frame delayed by the limit is forwarded, one delayed a
/// millisecond more is rejected.
#[test]
fn the_age_limit_holds_at_its_boundary_on_every_interface() {
    for row in ingress() {
        let limit = age_limit(row.0);
        let outcome = run(row, Some((Fault::Delay(limit), None)));
        assert_eq!(outcome.rejections(), vec![], "{}", row.0.topic);
        assert!(outcome.forwarded() > 2, "{}", row.0.topic);

        let late = limit + Duration::from_millis(1);
        let late_ms = u32::try_from(late.as_millis()).ok();
        let outcome = run(row, Some((Fault::Delay(late), None)));
        let rejected = outcome.rejections();
        assert!(!rejected.is_empty(), "{}", row.0.topic);
        assert!(
            rejected
                .iter()
                .all(|r| *r == Rejection::Late { age_ms: late_ms }),
            "{}: {rejected:?}",
            row.0.topic
        );
        outcome.assert_one_event_per_rejection(&row.0.topic);
    }
}

/// `N12` reports the time base invalid: every age check is reported invalid,
/// even for a frame well within its limit, and `TIME_BASE_INVALID` is
/// relayed to `N8`.
#[test]
fn an_invalid_time_base_rejects_every_age_check_on_every_interface() {
    let invalid = TimeBaseReport {
        valid: false,
        fault_code: FaultCode::TimeBaseInvalid.as_u32(),
    };
    for row in ingress() {
        let run = outcomewith(row, None, invalid, |_| true);
        assert_eq!(run.forwarded(), 0, "{}", row.0.topic);
        assert!(
            run.rejections()
                .iter()
                .all(|r| *r == Rejection::TimeBaseInvalid),
            "{}",
            row.0.topic
        );
        let mut expected = vec![FaultCode::TimeBaseInvalid];
        expected.extend(vec![FaultCode::E2eVerifyFail; run.rejections().len()]);
        assert_eq!(run.faults, expected, "{}", row.0.topic);
    }
}

/// Threats: insertion, masquerade, and addressing error, wrong interface
/// (Data ID). Needs a Data ID on the wire, which nano-ros does not carry
/// (`carrier.data_id: false` in the bringup's `config/e2e.yaml`,
/// docs/design/e2e-configuration.md, gap G1); until then `N1` has nothing to
/// check it against.
#[test]
#[ignore = "nano-ros nightly-2026-12-19 carries no Data ID (docs/design/e2e-configuration.md, gap G1)"]
fn masquerade_and_wrong_interface_are_events_on_every_interface() {
    assert!(E2eConfig::bringup().carrier_carries_data_id());
}

/// What gap G1 lets through today, stated as a test: a foreign frame with a
/// valid counter, stamp and CRC is forwarded.
#[test]
fn without_a_data_id_a_foreign_frame_is_forwarded() {
    if E2eConfig::bringup().carrier_carries_data_id() {
        return;
    }
    for row in ingress() {
        let run = run(row, Some((Fault::Foreign(0), Some(two_frames(row.0)))));
        assert_eq!(run.rejections(), vec![], "{}", row.0.topic);
    }
}
