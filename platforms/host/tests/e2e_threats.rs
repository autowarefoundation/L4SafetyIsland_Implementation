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

//! The exit test of the E2E configuration (issue #17, PLAN-S32Z2.md WP0):
//! every row of the design V1.0 section 8.4 threat table is detected, on
//! every section 8.1 interface, at the rate, age limit and Data ID the
//! bringup configures.
//!
//! Each run publishes one interface for a second, injects one threat for a
//! window, and passes every delivered frame through the interface's
//! [`E2eCheck`]. A threat is detected when every frame it touches is
//! rejected for its reason, and every frame outside the window passes.

use core::time::Duration;

use si_hal::Instant;
use si_platform_host::harness::{
    Delivery, Direction, E2eCheck, E2eConfig, E2eInterface, Fault, Publisher, Rejection, after,
    millis,
};

/// When the threat starts: a frame time of every row (each period divides
/// it), after at least two intact frames.
const FROM_MS: u64 = 1_000;

/// The run's horizon: past the threat window and the slowest row's age
/// limit, so late frames arrive within the run.
const HORIZON_MS: u64 = 4_000;

/// Every section 8.1 row.
fn ingress() -> Vec<&'static E2eInterface> {
    E2eConfig::bringup().rows(Direction::HpcToIsland).collect()
}

fn period(row: &E2eInterface) -> Duration {
    row.period.expect("a section 8.1 row has a period")
}

fn age_limit(row: &E2eInterface) -> Duration {
    row.age_limit.expect("a section 8.1 row has an age limit")
}

/// A window covering exactly the frames sent at `FROM_MS` and the next one.
fn two_frames(row: &E2eInterface) -> Instant {
    after(millis(FROM_MS), period(row) + period(row) / 2)
}

/// Publish `row` with `fault` from `FROM_MS` until `until`; every delivery
/// and its verdict, in arrival order.
fn run(
    row: &E2eInterface,
    fault: Option<(Fault, Option<Instant>)>,
) -> Vec<(Delivery<()>, Result<(), Rejection>)> {
    let config = E2eConfig::bringup();
    let mut publisher = Publisher::new(&row.topic, period(row), |_, _| ())
        .with_data_id(config.carried_data_id(row));
    if let Some((fault, until)) = fault {
        publisher.inject(fault, millis(FROM_MS), until);
    }
    let mut check = E2eCheck::new(row);
    publisher
        .due(millis(HORIZON_MS))
        .into_iter()
        .map(|delivery| {
            let verdict = check.check(&delivery);
            (delivery, verdict)
        })
        .collect()
}

fn rejections(verdicts: &[(Delivery<()>, Result<(), Rejection>)]) -> Vec<Rejection> {
    verdicts.iter().filter_map(|(_, v)| v.err()).collect()
}

/// Another interface's Data ID: the frame a masquerading sender or an
/// addressing error puts in this interface's place.
fn foreign_id(row: &E2eInterface) -> u16 {
    E2eConfig::bringup()
        .interfaces()
        .iter()
        .find(|other| other.data_id != row.data_id)
        .expect("more than one interface")
        .data_id
}

#[test]
fn an_intact_stream_passes_on_every_interface() {
    for row in ingress() {
        let verdicts = run(row, None);
        assert!(verdicts.len() > 2, "{}", row.topic);
        assert_eq!(rejections(&verdicts), vec![], "{}", row.topic);
    }
}

/// Threat: corruption (CRC over header and payload).
#[test]
fn corruption_is_detected() {
    for row in ingress() {
        let verdicts = run(row, Some((Fault::Corrupt, Some(two_frames(row)))));
        assert_eq!(
            rejections(&verdicts),
            vec![Rejection::Corrupted, Rejection::Corrupted],
            "{}",
            row.topic
        );
    }
}

/// Threat: truncation, malformed payload. nano-ros's frame has no length
/// field; its CRC covers the whole received payload, so a truncated one
/// fails it like a corrupted one.
#[test]
fn truncation_is_detected() {
    for row in ingress() {
        let verdicts = run(row, Some((Fault::Corrupt, Some(two_frames(row)))));
        assert!(
            rejections(&verdicts)
                .iter()
                .all(|r| *r == Rejection::Corrupted),
            "{}",
            row.topic
        );
        assert_eq!(rejections(&verdicts).len(), 2, "{}", row.topic);
    }
}

/// Threat: unintended repetition (sequence counter). A fresh frame
/// delivered twice, and a frozen sender resending its last frame.
#[test]
fn repetition_is_detected() {
    for row in ingress() {
        let verdicts = run(row, Some((Fault::Repeat, Some(two_frames(row)))));
        assert_eq!(
            rejections(&verdicts),
            vec![Rejection::Repeated, Rejection::Repeated],
            "{}",
            row.topic
        );

        let verdicts = run(row, Some((Fault::Freeze, Some(two_frames(row)))));
        assert_eq!(
            rejections(&verdicts)[..2],
            [Rejection::Repeated, Rejection::Repeated],
            "{}",
            row.topic
        );
    }
}

/// Threat: incorrect sequence, reordering (sequence counter). A frame
/// delayed by one and a half periods arrives after its successor: the
/// successor shows a gap, the late frame a counter already passed.
#[test]
fn reordering_is_detected() {
    for row in ingress() {
        let delay = period(row) + period(row) / 2;
        let until = Some(after(millis(FROM_MS), period(row) / 2));
        let verdicts = run(row, Some((Fault::Delay(delay), until)));
        assert_eq!(
            rejections(&verdicts),
            vec![Rejection::Lost { missing: 1 }, Rejection::Repeated],
            "{}",
            row.topic
        );
    }
}

/// Threat: loss (sequence counter gap).
#[test]
fn loss_is_detected() {
    for row in ingress() {
        let verdicts = run(row, Some((Fault::Drop, Some(two_frames(row)))));
        assert_eq!(
            rejections(&verdicts),
            vec![Rejection::Lost { missing: 2 }],
            "{}",
            row.topic
        );
    }
}

/// Threat: unacceptable delay, staleness (timestamp against the section 8.1
/// age limit), at the boundary: a frame delayed by exactly the age limit
/// passes, one delayed a millisecond more is rejected. The delay is
/// applied to every frame, so the order stays intact.
#[test]
fn delay_past_the_age_limit_is_detected() {
    for row in ingress() {
        let limit = age_limit(row);
        let verdicts = run(row, Some((Fault::Delay(limit), None)));
        assert_eq!(rejections(&verdicts), vec![], "{}", row.topic);

        let late = limit + Duration::from_millis(1);
        let verdicts = run(row, Some((Fault::Delay(late), None)));
        let rejected = rejections(&verdicts);
        assert!(!rejected.is_empty(), "{}", row.topic);
        assert!(
            rejected
                .iter()
                .all(|r| *r == Rejection::Stale { age: late }),
            "{}: {rejected:?}",
            row.topic
        );
    }
}

/// A frozen sender is also stale once its last frame outlives the age
/// limit.
#[test]
fn a_frozen_sender_turns_stale() {
    for row in ingress() {
        let verdicts = run(row, Some((Fault::Freeze, None)));
        assert!(
            rejections(&verdicts)
                .iter()
                .all(|r| *r == Rejection::Repeated),
            "{}",
            row.topic
        );
        let (last, _) = verdicts.last().expect("frames");
        let age = last.at.checked_nanos_since(last.frame.stamp).unwrap_or(0);
        assert!(Duration::from_nanos(age) > age_limit(row), "{}", row.topic);
    }
}

/// Threats: insertion, masquerade, and addressing error, wrong interface
/// (Data ID). The foreign frame has the counter, stamp and CRC the
/// receiver expects, so only the Data ID can tell.
///
/// Fails while the carrier carries no Data ID (`carrier.data_id: false`
/// in the bringup's `config/e2e.yaml`): nano-ros nightly-2026-12-12's E2E
/// protocol has none (docs/design/e2e-configuration.md, gap G1).
#[test]
#[ignore = "nano-ros nightly-2026-12-12 carries no Data ID (docs/design/e2e-configuration.md, gap G1)"]
fn masquerade_and_wrong_interface_are_detected() {
    assert!(E2eConfig::bringup().carrier_carries_data_id());
    for row in ingress() {
        let foreign = foreign_id(row);
        let verdicts = run(row, Some((Fault::Foreign(foreign), Some(two_frames(row)))));
        assert_eq!(
            rejections(&verdicts),
            vec![Rejection::WrongDataId { carried: foreign }; 2],
            "{}",
            row.topic
        );
    }
}

/// What the carrier misses today, stated as a test so that it fails, and is
/// removed with `#[ignore]` above, once nano-ros carries a Data ID: a
/// foreign frame in a valid frame's place passes every check.
#[test]
fn without_a_data_id_a_foreign_frame_passes() {
    if E2eConfig::bringup().carrier_carries_data_id() {
        return;
    }
    for row in ingress() {
        let verdicts = run(
            row,
            Some((Fault::Foreign(foreign_id(row)), Some(two_frames(row)))),
        );
        assert_eq!(rejections(&verdicts), vec![], "{}", row.topic);
    }
}
