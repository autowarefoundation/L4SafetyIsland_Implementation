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

//! `N1` `si_safety_gateway`: the verdict on every HPC frame (design V1.0
//! sections 8.1 and 8.4, WP0-WP3-SafetyFloor.md section 3).
//!
//! A thin adapter over nano-ros's E2E protocol (decision Q1): the validated
//! subscription reports per frame an [`Integrity`] (CRC, sequence, and the
//! age against the subscription's contract `max_latency`); this node turns
//! it into forward or reject.
//!
//! - **Forward** only a frame nano-ros found valid (a checked, matching CRC,
//!   no gap, no duplicate, not late), that decodes as its type, while `N12`
//!   reports the time base valid.
//! - **Reject** anything else, for the first [`Rejection`] that holds, and
//!   raise `E2E_VERIFY_FAIL` for it: a verification failure is a safety event
//!   for `N8` (B15), never a silent drop (section 8.4).
//! - **Time base.** The age nano-ros judges is the island's clock against the
//!   publisher's, so it holds only while `N12` reports the time base valid
//!   (A3). Until the first status, and while it is invalid, every age check
//!   is reported invalid ([`Rejection::TimeBaseInvalid`]), not passed. The
//!   `TIME_BASE_INVALID` a status carries is relayed to `N8`
//!   ([`FaultCode::reporter`]).
//! - **Not here.** Silence of a row is `N2`'s to detect. The Data ID rows of
//!   the threat table (masquerade, wrong interface) need a Data ID on the
//!   wire, which nano-ros does not carry yet
//!   (docs/design/e2e-configuration.md, gap G1).

use si_core::FaultCode;
use si_hal::Instant;

use crate::StepNode;

/// The design V1.0 section 8.1 rows, the interfaces `N1` verifies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ingress {
    /// `HpcHeartbeat`.
    Heartbeat,
    /// `HpcCapability`.
    Capability,
    /// `OddStatus`.
    OddStatus,
    /// The reference kinematic state.
    KinematicState,
    /// The reference acceleration.
    Acceleration,
    /// The gear command.
    GearCmd,
    /// The turn indicators command.
    TurnIndicatorsCmd,
    /// The hazard lights command.
    HazardLightsCmd,
    /// The trajectory.
    Trajectory,
    /// `SafetyCorridor`.
    Corridor,
    /// The operation mode state.
    OperationModeState,
    /// `PullOverRefuge`.
    Refuge,
    /// The object list (optional row, section 3.5).
    Objects,
}

impl Ingress {
    /// Every row, in the order of the node's contract.
    pub const ALL: [Self; 13] = [
        Self::Heartbeat,
        Self::Capability,
        Self::OddStatus,
        Self::KinematicState,
        Self::Acceleration,
        Self::GearCmd,
        Self::TurnIndicatorsCmd,
        Self::HazardLightsCmd,
        Self::Trajectory,
        Self::Corridor,
        Self::OperationModeState,
        Self::Refuge,
        Self::Objects,
    ];

    /// The row's subscription name in the node's contract.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Heartbeat => "heartbeat",
            Self::Capability => "capability",
            Self::OddStatus => "odd_status",
            Self::KinematicState => "kinematic_state",
            Self::Acceleration => "acceleration",
            Self::GearCmd => "gear_cmd",
            Self::TurnIndicatorsCmd => "turn_indicators_cmd",
            Self::HazardLightsCmd => "hazard_lights_cmd",
            Self::Trajectory => "trajectory",
            Self::Corridor => "corridor",
            Self::OperationModeState => "operation_mode_state",
            Self::Refuge => "refuge",
            Self::Objects => "objects",
        }
    }

    /// The row with subscription name `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|row| row.name() == name)
    }
}

/// nano-ros's verdict on one frame (`nros_rmw::IntegrityStatus`), field by
/// field, so that this crate names no middleware type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Integrity {
    /// Frames missing before this one.
    pub gap: i64,
    /// The counter is not past the last one: repeated or reordered.
    pub duplicate: bool,
    /// The CRC matched (`Some(true)`), did not (`Some(false)`), or never
    /// reached the subscriber (`None`).
    pub crc_valid: Option<bool>,
    /// The frame came from another publisher than the tracked one; the
    /// sequence started again from it.
    pub publisher_changed: bool,
    /// The frame's age on arrival, when it can be judged.
    pub age_ms: Option<u32>,
    /// Older than the subscription's `max_latency`, or of an age that cannot
    /// be judged.
    pub late: bool,
}

/// One frame of a section 8.1 row, as the subscription received it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The row.
    pub ingress: Ingress,
    /// nano-ros's verdict; `None` when the subscription delivered none.
    pub integrity: Option<Integrity>,
    /// The payload decodes as the row's type.
    pub well_formed: bool,
}

/// `N12`'s status (A3), as far as `N1` reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeBaseReport {
    /// The time base is fit for age checks.
    pub valid: bool,
    /// `TimeBaseStatus.fault_code`.
    pub fault_code: u32,
}

/// What one step reads: a time-base status, a frame, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GatewayInput {
    /// A status from `N12`, applied before the frame.
    pub time_base: Option<TimeBaseReport>,
    /// A frame of a section 8.1 row.
    pub frame: Option<Frame>,
}

/// Why a frame is rejected: the section 8.4 threat it shows, or why its age
/// cannot be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// No verdict, or no CRC reached the subscriber: nothing was verified.
    Unchecked,
    /// The CRC does not match: corruption or truncation in transit.
    Corrupted,
    /// The payload does not decode as the row's type: truncated or malformed
    /// at the sender.
    Malformed,
    /// The counter is not past the last one: repetition or reordering.
    Repeated,
    /// The counter skipped frames: loss.
    Lost {
        /// How many.
        missing: i64,
    },
    /// The age check: the time base is not valid, so the age is not judged.
    TimeBaseInvalid,
    /// The age check: older than the row's limit, or of no judgeable age.
    Late {
        /// The age on arrival, when known.
        age_ms: Option<u32>,
    },
}

impl Rejection {
    /// A short name for logs and traces.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Corrupted => "corrupted",
            Self::Malformed => "malformed",
            Self::Repeated => "repeated",
            Self::Lost { .. } => "lost",
            Self::TimeBaseInvalid => "age not judged: time base invalid",
            Self::Late { .. } => "late",
        }
    }
}

/// The verdict on one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Verified: publish it to its consumers.
    Forward(Ingress),
    /// Rejected, raised as `E2E_VERIFY_FAIL`.
    Reject(Ingress, Rejection),
}

/// What one step produces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GatewayOutput {
    /// The verdict on the step's frame, if it had one.
    pub verdict: Option<Verdict>,
    /// `TIME_BASE_INVALID`, relayed from the step's status.
    pub time_base_fault: Option<FaultCode>,
    /// `E2E_VERIFY_FAIL` for a rejected frame.
    pub frame_fault: Option<FaultCode>,
}

impl GatewayOutput {
    /// Every fault the step raises, in order.
    pub fn faults(&self) -> impl Iterator<Item = FaultCode> {
        self.time_base_fault.into_iter().chain(self.frame_fault)
    }
}

/// The node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SafetyGateway {
    time_base_valid: bool,
}

impl SafetyGateway {
    /// A gateway that has seen no time-base status: its age checks are
    /// invalid until `N12` reports the time base valid.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            time_base_valid: false,
        }
    }

    /// The age checks are trusted: the newest status said the time base is
    /// valid.
    #[must_use]
    pub const fn time_base_valid(&self) -> bool {
        self.time_base_valid
    }

    fn check(self, frame: &Frame) -> Result<(), Rejection> {
        let integrity = frame.integrity.ok_or(Rejection::Unchecked)?;
        match integrity.crc_valid {
            Some(true) => {}
            Some(false) => return Err(Rejection::Corrupted),
            None => return Err(Rejection::Unchecked),
        }
        if !frame.well_formed {
            return Err(Rejection::Malformed);
        }
        if integrity.duplicate {
            return Err(Rejection::Repeated);
        }
        if integrity.gap != 0 {
            return Err(Rejection::Lost {
                missing: integrity.gap,
            });
        }
        if !self.time_base_valid {
            return Err(Rejection::TimeBaseInvalid);
        }
        if integrity.late {
            return Err(Rejection::Late {
                age_ms: integrity.age_ms,
            });
        }
        Ok(())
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
        if let Some(frame) = input.frame {
            let verdict = match self.check(&frame) {
                Ok(()) => Verdict::Forward(frame.ingress),
                Err(why) => {
                    output.frame_fault = Some(FaultCode::E2eVerifyFail);
                    Verdict::Reject(frame.ingress, why)
                }
            };
            output.verdict = Some(verdict);
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use si_core::FaultCode;
    use si_hal::Instant;

    use super::{
        Frame, GatewayInput, GatewayOutput, Ingress, Integrity, Rejection, SafetyGateway,
        TimeBaseReport, Verdict,
    };
    use crate::StepNode;

    const VALID: TimeBaseReport = TimeBaseReport {
        valid: true,
        fault_code: 0,
    };
    const INVALID: TimeBaseReport = TimeBaseReport {
        valid: false,
        fault_code: FaultCode::TimeBaseInvalid.as_u32(),
    };

    fn good() -> Integrity {
        Integrity {
            crc_valid: Some(true),
            age_ms: Some(1),
            ..Integrity::default()
        }
    }

    fn frame(ingress: Ingress, integrity: Integrity) -> Frame {
        Frame {
            ingress,
            integrity: Some(integrity),
            well_formed: true,
        }
    }

    fn step(gateway: &mut SafetyGateway, input: GatewayInput) -> GatewayOutput {
        gateway.step(&input, Instant::from_nanos(0))
    }

    fn verdict(gateway: &mut SafetyGateway, frame: Frame) -> GatewayOutput {
        step(
            gateway,
            GatewayInput {
                time_base: None,
                frame: Some(frame),
            },
        )
    }

    fn valid_gateway() -> SafetyGateway {
        let mut gateway = SafetyGateway::new();
        step(
            &mut gateway,
            GatewayInput {
                time_base: Some(VALID),
                frame: None,
            },
        );
        gateway
    }

    #[test]
    fn names_round_trip() {
        for row in Ingress::ALL {
            assert_eq!(Ingress::from_name(row.name()), Some(row));
        }
        assert_eq!(Ingress::from_name("island_state"), None);
    }

    #[test]
    fn a_valid_frame_is_forwarded_without_a_fault() {
        let mut gateway = valid_gateway();
        for row in Ingress::ALL {
            let output = verdict(&mut gateway, frame(row, good()));
            assert_eq!(output.verdict, Some(Verdict::Forward(row)));
            assert_eq!(output.faults().count(), 0);
        }
    }

    #[test]
    fn a_new_publisher_is_not_a_failure() {
        let mut gateway = valid_gateway();
        let integrity = Integrity {
            publisher_changed: true,
            ..good()
        };
        let output = verdict(&mut gateway, frame(Ingress::Heartbeat, integrity));
        assert_eq!(output.verdict, Some(Verdict::Forward(Ingress::Heartbeat)));
    }

    #[test]
    fn every_rejection_is_an_e2e_verify_fail() {
        let cases = [
            (
                Frame {
                    ingress: Ingress::Heartbeat,
                    integrity: None,
                    well_formed: true,
                },
                Rejection::Unchecked,
            ),
            (
                frame(
                    Ingress::Heartbeat,
                    Integrity {
                        crc_valid: None,
                        ..good()
                    },
                ),
                Rejection::Unchecked,
            ),
            (
                frame(
                    Ingress::Trajectory,
                    Integrity {
                        crc_valid: Some(false),
                        ..good()
                    },
                ),
                Rejection::Corrupted,
            ),
            (
                Frame {
                    well_formed: false,
                    ..frame(Ingress::Refuge, good())
                },
                Rejection::Malformed,
            ),
            (
                frame(
                    Ingress::GearCmd,
                    Integrity {
                        duplicate: true,
                        ..good()
                    },
                ),
                Rejection::Repeated,
            ),
            (
                frame(Ingress::Capability, Integrity { gap: 2, ..good() }),
                Rejection::Lost { missing: 2 },
            ),
            (
                frame(
                    Ingress::KinematicState,
                    Integrity {
                        age_ms: Some(61),
                        late: true,
                        ..good()
                    },
                ),
                Rejection::Late { age_ms: Some(61) },
            ),
            (
                frame(
                    Ingress::Objects,
                    Integrity {
                        age_ms: None,
                        late: true,
                        ..good()
                    },
                ),
                Rejection::Late { age_ms: None },
            ),
        ];
        for (frame, why) in cases {
            let mut gateway = valid_gateway();
            let output = verdict(&mut gateway, frame);
            assert_eq!(output.verdict, Some(Verdict::Reject(frame.ingress, why)));
            assert_eq!(output.time_base_fault, None);
            assert_eq!(output.frame_fault, Some(FaultCode::E2eVerifyFail));
        }
    }

    #[test]
    fn corruption_is_reported_before_what_a_corrupted_frame_also_shows() {
        let mut gateway = valid_gateway();
        let integrity = Integrity {
            crc_valid: Some(false),
            duplicate: true,
            late: true,
            ..good()
        };
        let output = verdict(
            &mut gateway,
            Frame {
                well_formed: false,
                ..frame(Ingress::Corridor, integrity)
            },
        );
        assert_eq!(
            output.verdict,
            Some(Verdict::Reject(Ingress::Corridor, Rejection::Corrupted))
        );
    }

    #[test]
    fn age_checks_are_invalid_before_the_first_time_base_status() {
        let mut gateway = SafetyGateway::new();
        let output = verdict(&mut gateway, frame(Ingress::Heartbeat, good()));
        assert_eq!(
            output.verdict,
            Some(Verdict::Reject(
                Ingress::Heartbeat,
                Rejection::TimeBaseInvalid
            ))
        );
        assert_eq!(output.frame_fault, Some(FaultCode::E2eVerifyFail));
    }

    #[test]
    fn an_invalid_time_base_invalidates_every_age_check_and_is_relayed() {
        let mut gateway = valid_gateway();
        let output = step(
            &mut gateway,
            GatewayInput {
                time_base: Some(INVALID),
                frame: Some(frame(Ingress::Heartbeat, good())),
            },
        );
        let mut faults = output.faults();
        assert_eq!(faults.next(), Some(FaultCode::TimeBaseInvalid));
        assert_eq!(faults.next(), Some(FaultCode::E2eVerifyFail));
        assert_eq!(faults.next(), None);
        assert!(!gateway.time_base_valid());
        for row in Ingress::ALL {
            let output = verdict(&mut gateway, frame(row, good()));
            assert_eq!(
                output.verdict,
                Some(Verdict::Reject(row, Rejection::TimeBaseInvalid))
            );
        }
        let output = step(
            &mut gateway,
            GatewayInput {
                time_base: Some(VALID),
                frame: Some(frame(Ingress::Heartbeat, good())),
            },
        );
        assert_eq!(output.verdict, Some(Verdict::Forward(Ingress::Heartbeat)));
        assert_eq!(output.faults().count(), 0);
    }

    #[test]
    fn a_time_base_still_locking_is_not_relayed_as_a_fault() {
        let mut gateway = SafetyGateway::new();
        let output = step(
            &mut gateway,
            GatewayInput {
                time_base: Some(TimeBaseReport {
                    valid: false,
                    fault_code: 0,
                }),
                frame: None,
            },
        );
        assert_eq!(output.faults().count(), 0);
    }

    #[test]
    fn a_sequence_failure_is_named_before_the_time_base() {
        let mut gateway = SafetyGateway::new();
        let integrity = Integrity { gap: 1, ..good() };
        let output = verdict(&mut gateway, frame(Ingress::Refuge, integrity));
        assert_eq!(
            output.verdict,
            Some(Verdict::Reject(
                Ingress::Refuge,
                Rejection::Lost { missing: 1 }
            ))
        );
    }
}
