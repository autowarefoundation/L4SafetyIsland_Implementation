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

//! `N1` `si_safety_gateway`: the reporter of the island's E2E verdicts
//! (design V1.0 sections 8.1 and 8.4, WP0-WP3-SafetyFloor.md section 3).
//!
//! The island's consumers subscribe the section 8.1 topics themselves, and
//! nano-ros checks every frame in the transport against the Data ID, CRC,
//! length, counter and the age limit the consumer's contract row states. A
//! frame that fails is refused, or delivered with a verdict that is not
//! valid; the transport hands each such verdict to the image's fault sink,
//! which copies it into a bounded queue. This node reads the verdicts drained
//! from that queue on its timer.
//!
//! - **Every verdict is one `E2E_VERIFY_FAIL`** for `N8` (B15): a
//!   verification failure is a safety event, never a silent drop.
//! - **A verdict the queue had no room for is reported too**: the step reads
//!   the queue's drop count, and a count that moved since the previous step
//!   is one more `E2E_VERIFY_FAIL`, so a burst never passes unreported.
//! - **Time base.** The age the transport judges compares the publisher's
//!   clock with the island's, so it holds only while `N12` reports the time
//!   base valid (A3). The `TIME_BASE_INVALID` a status carries is relayed to
//!   `N8` ([`FaultCode::reporter`]); before the first status, and while it is
//!   invalid, [`SafetyGateway::ages_trusted`] is false. On each status the
//!   binding hands it to the transport, which then judges every frame under
//!   an age limit late: reported, never passed.
//! - **Not here.** Silence of a row is its consumer's or `N2`'s to detect.

use si_core::FaultCode;
use si_hal::Instant;

use crate::StepNode;

/// Why the transport refused a frame: it had no message to deliver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Shorter than the frame header.
    ShortHeader,
    /// The payload is not as long as the header declares: truncated, or
    /// with bytes in excess.
    LengthMismatch,
    /// The CRC does not match: corrupted in transit.
    CrcMismatch,
    /// An intact frame of another interface: insertion, masquerade or an
    /// addressing error.
    WrongDataId {
        /// The Data ID the frame carries.
        carried: u16,
    },
}

/// What was wrong with a frame that carried a message: nano-ros's
/// `Judged`, field by field, so that this crate names no middleware type.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Judgement {
    /// Frames lost just before this one; 0 for none.
    pub lost: u32,
    /// Not past the last frame taken: repeated or reordered.
    pub repeated: bool,
    /// Older than the consumer's age limit, or of an age that cannot be
    /// judged.
    pub late: bool,
    /// The frame's age on arrival in ms, when it can be judged.
    pub age_ms: Option<u32>,
    /// The first frame of another publisher.
    pub publisher_changed: bool,
    /// The message was not handed to the consumer.
    pub withheld: bool,
}

/// The transport's verdict on one frame that was not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerdictKind {
    /// No message was delivered.
    Refused(Refusal),
    /// A message whose status is not valid.
    Judged(Judgement),
}

/// One verdict as the fault sink copied it: fixed size (at most 32 bytes),
/// no reference into the transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct E2eVerdict {
    /// The Data ID the subscription expects, which names the interface.
    pub data_id: u16,
    /// What was wrong.
    pub kind: VerdictKind,
    /// Frames the subscription has refused so far.
    pub refused: u32,
    /// Frames the subscription has reported so far.
    pub reported: u32,
}

impl E2eVerdict {
    const EMPTY: Self = Self {
        data_id: 0,
        kind: VerdictKind::Refused(Refusal::ShortHeader),
        refused: 0,
        reported: 0,
    };
}

/// The most verdicts one step reads: the capacity of the binding's queue, so
/// one step can take all of it.
pub const MAX_VERDICTS: usize = 32;

/// The verdicts drained for one step, at most [`MAX_VERDICTS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdicts {
    items: [E2eVerdict; MAX_VERDICTS],
    len: usize,
}

impl Default for Verdicts {
    fn default() -> Self {
        Self::new()
    }
}

impl Verdicts {
    /// No verdict.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            items: [E2eVerdict::EMPTY; MAX_VERDICTS],
            len: 0,
        }
    }

    /// Add `verdict`.
    ///
    /// # Errors
    ///
    /// `verdict` back when [`MAX_VERDICTS`] are held.
    pub fn push(&mut self, verdict: E2eVerdict) -> Result<(), E2eVerdict> {
        let Some(slot) = self.items.get_mut(self.len) else {
            return Err(verdict);
        };
        *slot = verdict;
        self.len += 1;
        Ok(())
    }

    /// The verdicts held, in arrival order.
    #[must_use]
    pub fn as_slice(&self) -> &[E2eVerdict] {
        &self.items[..self.len]
    }

    /// How many are held.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// None is held.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// No more fit.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.len == MAX_VERDICTS
    }
}

/// `N12`'s status (A3), as far as `N1` reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeBaseReport {
    /// The time base is fit for age checks.
    pub valid: bool,
    /// `TimeBaseStatus.fault_code`.
    pub fault_code: u32,
}

/// What one step reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GatewayInput {
    /// A status from `N12`.
    pub time_base: Option<TimeBaseReport>,
    /// The verdicts drained since the previous step.
    pub verdicts: Verdicts,
    /// The queue's drop count: verdicts it had no room for since boot,
    /// wrapping.
    pub dropped: u32,
}

/// What one step produces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GatewayOutput {
    /// `TIME_BASE_INVALID`, relayed from the step's status.
    pub time_base_fault: Option<FaultCode>,
    /// Verdicts reported, one `E2E_VERIFY_FAIL` each.
    pub verdicts: usize,
    /// Verdicts dropped since the previous step; one more `E2E_VERIFY_FAIL`
    /// when not zero.
    pub dropped: u32,
}

impl GatewayOutput {
    /// Every fault the step raises, in order: the relayed time-base fault,
    /// one per verdict, then one for the dropped verdicts.
    pub fn faults(&self) -> impl Iterator<Item = FaultCode> {
        self.time_base_fault
            .into_iter()
            .chain(core::iter::repeat_n(
                FaultCode::E2eVerifyFail,
                self.verdicts,
            ))
            .chain((self.dropped > 0).then_some(FaultCode::E2eVerifyFail))
    }
}

/// The node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SafetyGateway {
    time_base_valid: bool,
    dropped_seen: u32,
}

impl SafetyGateway {
    /// A node that has seen no time-base status and no dropped verdict.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            time_base_valid: false,
            dropped_seen: 0,
        }
    }

    /// The ages the transport judges can be trusted: the newest status said
    /// the time base is valid.
    #[must_use]
    pub const fn ages_trusted(&self) -> bool {
        self.time_base_valid
    }
}

impl StepNode for SafetyGateway {
    type Input = GatewayInput;
    type Output = GatewayOutput;

    fn step(&mut self, input: &GatewayInput, _now: Instant) -> GatewayOutput {
        let mut output = GatewayOutput::default();
        if let Some(status) = input.time_base {
            self.time_base_valid = status.valid;
            output.time_base_fault = FaultCode::from_u32(status.fault_code)
                .filter(|code| *code == FaultCode::TimeBaseInvalid);
        }
        output.verdicts = input.verdicts.len();
        output.dropped = input.dropped.wrapping_sub(self.dropped_seen);
        self.dropped_seen = input.dropped;
        output
    }
}

#[cfg(test)]
mod tests {
    use si_core::FaultCode;
    use si_hal::Instant;

    use super::{
        E2eVerdict, GatewayInput, GatewayOutput, Judgement, MAX_VERDICTS, Refusal, SafetyGateway,
        TimeBaseReport, VerdictKind, Verdicts,
    };
    use crate::StepNode;

    const FAIL: FaultCode = FaultCode::E2eVerifyFail;

    fn refused(data_id: u16, why: Refusal) -> E2eVerdict {
        E2eVerdict {
            data_id,
            kind: VerdictKind::Refused(why),
            refused: 1,
            reported: 1,
        }
    }

    fn judged(data_id: u16, judgement: Judgement) -> E2eVerdict {
        E2eVerdict {
            data_id,
            kind: VerdictKind::Judged(judgement),
            refused: 0,
            reported: 1,
        }
    }

    fn with(verdicts: &[E2eVerdict], dropped: u32) -> GatewayInput {
        let mut held = Verdicts::new();
        for verdict in verdicts {
            held.push(*verdict).expect("room");
        }
        GatewayInput {
            time_base: None,
            verdicts: held,
            dropped,
        }
    }

    fn step(node: &mut SafetyGateway, input: &GatewayInput) -> GatewayOutput {
        node.step(input, Instant::from_nanos(0))
    }

    fn raises(output: &GatewayOutput, expected: &[FaultCode]) -> bool {
        output.faults().eq(expected.iter().copied())
    }

    #[test]
    fn a_verdict_is_at_most_32_bytes() {
        assert!(core::mem::size_of::<E2eVerdict>() <= 32);
    }

    #[test]
    fn no_verdict_raises_nothing() {
        let mut node = SafetyGateway::new();
        for _ in 0..3 {
            assert!(raises(&step(&mut node, &with(&[], 0)), &[]));
        }
    }

    #[test]
    fn every_verdict_is_one_e2e_verify_fail() {
        let verdicts = [
            refused(0x03, Refusal::CrcMismatch),
            refused(0x03, Refusal::ShortHeader),
            refused(0x0101, Refusal::LengthMismatch),
            refused(0x01, Refusal::WrongDataId { carried: 0x02 }),
            judged(
                0x01,
                Judgement {
                    repeated: true,
                    withheld: true,
                    ..Judgement::default()
                },
            ),
            judged(
                0x02,
                Judgement {
                    lost: 2,
                    ..Judgement::default()
                },
            ),
            judged(
                0x0106,
                Judgement {
                    late: true,
                    age_ms: Some(2_001),
                    withheld: true,
                    ..Judgement::default()
                },
            ),
            judged(
                0x0103,
                Judgement {
                    publisher_changed: true,
                    ..Judgement::default()
                },
            ),
        ];
        let mut node = SafetyGateway::new();
        for verdict in verdicts {
            let output = step(&mut node, &with(&[verdict], 0));
            assert!(raises(&output, &[FAIL]), "{verdict:?}");
        }
        let output = step(&mut node, &with(&verdicts, 0));
        assert!(raises(&output, &[FAIL; 8]));
    }

    #[test]
    fn a_full_batch_is_reported_whole() {
        let mut held = Verdicts::new();
        for _ in 0..MAX_VERDICTS {
            held.push(refused(0x03, Refusal::CrcMismatch))
                .expect("room");
        }
        assert!(held.is_full());
        assert!(held.push(refused(0x03, Refusal::CrcMismatch)).is_err());
        let output = step(
            &mut SafetyGateway::new(),
            &GatewayInput {
                time_base: None,
                verdicts: held,
                dropped: 0,
            },
        );
        assert!(raises(&output, &[FAIL; MAX_VERDICTS]));
    }

    #[test]
    fn dropped_verdicts_are_reported_once_per_step_they_grow_in() {
        let mut node = SafetyGateway::new();
        let output = step(&mut node, &with(&[], 5));
        assert_eq!(output.dropped, 5);
        assert!(raises(&output, &[FAIL]));
        let output = step(&mut node, &with(&[], 5));
        assert_eq!(output.dropped, 0);
        assert!(raises(&output, &[]));
        let output = step(&mut node, &with(&[refused(0x03, Refusal::CrcMismatch)], 6));
        assert_eq!(output.dropped, 1);
        assert!(raises(&output, &[FAIL, FAIL]));
    }

    #[test]
    fn the_drop_count_wraps() {
        let mut node = SafetyGateway::new();
        step(&mut node, &with(&[], u32::MAX));
        let output = step(&mut node, &with(&[], 1));
        assert_eq!(output.dropped, 2);
        assert!(raises(&output, &[FAIL]));
    }

    #[test]
    fn time_base_invalid_is_relayed_and_ages_are_not_trusted() {
        let mut node = SafetyGateway::new();
        assert!(!node.ages_trusted(), "not before the first status");
        let valid = GatewayInput {
            time_base: Some(TimeBaseReport {
                valid: true,
                fault_code: 0,
            }),
            ..GatewayInput::default()
        };
        assert!(raises(&step(&mut node, &valid), &[]));
        assert!(node.ages_trusted());
        let late = judged(
            0x03,
            Judgement {
                late: true,
                ..Judgement::default()
            },
        );
        let invalid = GatewayInput {
            time_base: Some(TimeBaseReport {
                valid: false,
                fault_code: FaultCode::TimeBaseInvalid.as_u32(),
            }),
            ..with(&[late], 0)
        };
        let output = step(&mut node, &invalid);
        assert!(!node.ages_trusted());
        assert!(raises(&output, &[FaultCode::TimeBaseInvalid, FAIL]));
        assert!(raises(&step(&mut node, &valid), &[]));
        assert!(node.ages_trusted());
    }

    #[test]
    fn only_time_base_invalid_is_relayed() {
        let mut node = SafetyGateway::new();
        for code in [
            FaultCode::None,
            FaultCode::E2eVerifyFail,
            FaultCode::HpcLivenessLost,
        ] {
            let input = GatewayInput {
                time_base: Some(TimeBaseReport {
                    valid: false,
                    fault_code: code.as_u32(),
                }),
                ..GatewayInput::default()
            };
            assert!(raises(&step(&mut node, &input), &[]), "{code:?}");
            assert!(!node.ages_trusted());
        }
    }
}
