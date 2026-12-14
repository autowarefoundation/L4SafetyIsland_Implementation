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

//! The island safety state machine of `N3` `si_state_machine` as data
//! (design V1.0 sections 3.2, 5.3 and 6.1).
//!
//! [`TRANSITIONS`] is the whole machine: a transition fires when its source
//! mode, its event and its guard match, and the first matching row wins. A
//! pair with no row keeps the mode. The table holds the design's rules
//! directly:
//!
//! - `EMERGENCY_STOP` (B4) has a row from every other mode on
//!   [`Event::Blind`], with no guard, and its only row out goes to
//!   `SAFE_STOP`.
//! - Every other edge is one-way down the ladder, except the two the design
//!   allows back up: `LANE_KEEP_HOLD -> ADS_ACTIVE` on `N2`'s recovery
//!   verdict, and `DEGRADED -> ADS_ACTIVE` once the narrower domain held.
//! - The B1, B2 and B3 guards gate their behaviours; while one is false the
//!   machine takes the bounded stop instead (`MRM_PREPARE`), or B4 where the
//!   design's fork says so.

/// The island mode (`IslandMode.mode`, `IslandState.mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Mode {
    /// Power-on.
    Boot = 0,
    /// The island checks itself.
    SelfTest = 1,
    /// Ready; the HPC does not drive.
    Standby = 2,
    /// The HPC drives in an accepted ODD; the island supervises.
    AdsActive = 3,
    /// B1: the HPC drives in a narrower domain, capped meanwhile.
    Degraded = 4,
    /// B2: the island holds the lane after HPC loss, for at most `T_hold`.
    LaneKeepHold = 5,
    /// The bounded stop is staged: B3 or the in-lane stop.
    MrmPrepare = 6,
    /// The bounded stop runs.
    MrmExecute = 7,
    /// The bounded stop reached standstill.
    MrmComplete = 8,
    /// B4: blind emergency stop where the vehicle stands.
    EmergencyStop = 9,
    /// Secured standstill, gear P.
    SafeStop = 10,
}

impl Mode {
    /// Every mode, in number order.
    pub const ALL: [Self; 11] = [
        Self::Boot,
        Self::SelfTest,
        Self::Standby,
        Self::AdsActive,
        Self::Degraded,
        Self::LaneKeepHold,
        Self::MrmPrepare,
        Self::MrmExecute,
        Self::MrmComplete,
        Self::EmergencyStop,
        Self::SafeStop,
    ];

    /// The number on the wire.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// The name of the `MODE_*` constant without its prefix.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Boot => "BOOT",
            Self::SelfTest => "SELF_TEST",
            Self::Standby => "STANDBY",
            Self::AdsActive => "ADS_ACTIVE",
            Self::Degraded => "DEGRADED",
            Self::LaneKeepHold => "LANE_KEEP_HOLD",
            Self::MrmPrepare => "MRM_PREPARE",
            Self::MrmExecute => "MRM_EXECUTE",
            Self::MrmComplete => "MRM_COMPLETE",
            Self::EmergencyStop => "EMERGENCY_STOP",
            Self::SafeStop => "SAFE_STOP",
        }
    }

    /// True while the island holds authority: from the B2 hold down.
    #[must_use]
    pub const fn island_has_authority(self) -> bool {
        matches!(
            self,
            Self::LaneKeepHold
                | Self::MrmPrepare
                | Self::MrmExecute
                | Self::MrmComplete
                | Self::EmergencyStop
                | Self::SafeStop
        )
    }
}

/// What can move the machine, in the order a step tests them: capability
/// loss first, then executor loss, then situation (design V1.0 section 3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    /// B4 trigger: `N8`'s verdict at `BLACKOUT` severity (camera lost, or
    /// the actuators not tracking).
    Blind,
    /// `N8`'s verdict at `HPC_LOST` severity.
    HpcLost,
    /// `N8`'s verdict at `DEGRADE` severity.
    Degrade,
    /// No valid camera corridor (`N16`'s snapshot, C16).
    LaneLost,
    /// B1's deadline `T_odd` expired with the HPC alive (`N19`, C24).
    OddExhausted,
    /// B2's hold budget `T_hold` expired.
    HoldExpired,
    /// `N2` re-qualified the HPC over the confirmation window (D2).
    HpcRequalified,
    /// The narrower domain held for the recovery window (`N19`, C24).
    OddRestored,
    /// Boot finished.
    Booted,
    /// The self-test passed.
    SelfTestPassed,
    /// The HPC engaged autonomous driving.
    Engaged,
    /// The bounded stop has been staged for one cycle.
    Staged,
    /// The vehicle is at standstill.
    Standstill,
    /// The standstill has been secured for one cycle.
    Secured,
}

impl Event {
    /// Every event, in the order a step tests them.
    pub const ALL: [Self; 14] = [
        Self::Blind,
        Self::HpcLost,
        Self::Degrade,
        Self::LaneLost,
        Self::OddExhausted,
        Self::HoldExpired,
        Self::HpcRequalified,
        Self::OddRestored,
        Self::Booted,
        Self::SelfTestPassed,
        Self::Engaged,
        Self::Staged,
        Self::Standstill,
        Self::Secured,
    ];
}

/// The behaviour guards. In WP3 they are stubbed false
/// (WP0-WP3-SafetyFloor.md section 4, `N3`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)]
pub struct Guards {
    /// B1 is available: the HPC can be constrained to a narrower domain.
    pub b1: bool,
    /// B2 is available: the camera sees the lane, so the island can hold it.
    pub b2: bool,
    /// B3 is available: the camera sees the lane and a refuge can be
    /// verified.
    pub b3: bool,
}

/// A transition's condition on the guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Guard {
    /// None: the transition always fires on its event.
    None,
    /// B1 available.
    B1,
    /// B1 not available.
    NotB1,
    /// B2 available.
    B2,
    /// B2 not available.
    NotB2,
    /// B3 available.
    B3,
    /// B3 not available.
    NotB3,
}

impl Guard {
    /// True when `guards` satisfy the condition.
    #[must_use]
    pub const fn holds(self, guards: Guards) -> bool {
        match self {
            Self::None => true,
            Self::B1 => guards.b1,
            Self::NotB1 => !guards.b1,
            Self::B2 => guards.b2,
            Self::NotB2 => !guards.b2,
            Self::B3 => guards.b3,
            Self::NotB3 => !guards.b3,
        }
    }
}

/// One row of the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Transition {
    /// The mode it leaves.
    pub from: Mode,
    /// The event it fires on.
    pub event: Event,
    /// Its guard.
    pub guard: Guard,
    /// The mode it enters.
    pub to: Mode,
}

const fn row(from: Mode, event: Event, guard: Guard, to: Mode) -> Transition {
    Transition {
        from,
        event,
        guard,
        to,
    }
}

const fn blind(from: Mode) -> Transition {
    row(from, Event::Blind, Guard::None, Mode::EmergencyStop)
}

/// The machine. Read it by source mode.
pub const TRANSITIONS: [Transition; 30] = [
    // B4 from every other mode, unguarded (section 6.1, N3).
    blind(Mode::Boot),
    blind(Mode::SelfTest),
    blind(Mode::Standby),
    blind(Mode::AdsActive),
    blind(Mode::Degraded),
    blind(Mode::LaneKeepHold),
    blind(Mode::MrmPrepare),
    blind(Mode::MrmExecute),
    blind(Mode::MrmComplete),
    blind(Mode::SafeStop),
    // B4's only successor.
    row(
        Mode::EmergencyStop,
        Event::Standstill,
        Guard::None,
        Mode::SafeStop,
    ),
    // Start-up.
    row(Mode::Boot, Event::Booted, Guard::None, Mode::SelfTest),
    row(
        Mode::SelfTest,
        Event::SelfTestPassed,
        Guard::None,
        Mode::Standby,
    ),
    row(Mode::Standby, Event::Engaged, Guard::None, Mode::AdsActive),
    // HPC lost: B2, else the bounded stop (sections 3.2 and 5.3).
    row(
        Mode::AdsActive,
        Event::HpcLost,
        Guard::B2,
        Mode::LaneKeepHold,
    ),
    row(
        Mode::AdsActive,
        Event::HpcLost,
        Guard::NotB2,
        Mode::MrmPrepare,
    ),
    row(
        Mode::Degraded,
        Event::HpcLost,
        Guard::B2,
        Mode::LaneKeepHold,
    ),
    row(
        Mode::Degraded,
        Event::HpcLost,
        Guard::NotB2,
        Mode::MrmPrepare,
    ),
    // ODD margin lost: B1, else the bounded stop.
    row(Mode::AdsActive, Event::Degrade, Guard::B1, Mode::Degraded),
    row(
        Mode::AdsActive,
        Event::Degrade,
        Guard::NotB1,
        Mode::MrmPrepare,
    ),
    // B1 exhausted with the HPC alive: B3 (section 3.2, T_odd table).
    row(
        Mode::Degraded,
        Event::OddExhausted,
        Guard::None,
        Mode::MrmPrepare,
    ),
    // B1's edge back up: the narrower domain held.
    row(
        Mode::Degraded,
        Event::OddRestored,
        Guard::B1,
        Mode::AdsActive,
    ),
    // B2's hand-back: the HPC re-qualified (section 6.1, N2 and N3).
    row(
        Mode::LaneKeepHold,
        Event::HpcRequalified,
        Guard::None,
        Mode::AdsActive,
    ),
    // B2's fork at T_hold: B3 if the camera sees the lane, else B4.
    row(
        Mode::LaneKeepHold,
        Event::HoldExpired,
        Guard::B3,
        Mode::MrmPrepare,
    ),
    row(
        Mode::LaneKeepHold,
        Event::HoldExpired,
        Guard::NotB3,
        Mode::EmergencyStop,
    ),
    // B2 loses the lane before T_hold: B4 (section 3.2 diagram, B2 -> B4).
    row(
        Mode::LaneKeepHold,
        Event::LaneLost,
        Guard::None,
        Mode::EmergencyStop,
    ),
    // The bounded stop.
    row(
        Mode::MrmPrepare,
        Event::Staged,
        Guard::None,
        Mode::MrmExecute,
    ),
    row(
        Mode::MrmExecute,
        Event::Standstill,
        Guard::None,
        Mode::MrmComplete,
    ),
    row(
        Mode::MrmComplete,
        Event::Secured,
        Guard::None,
        Mode::SafeStop,
    ),
    // Already at standstill when the stop was staged.
    row(
        Mode::MrmPrepare,
        Event::Standstill,
        Guard::None,
        Mode::MrmComplete,
    ),
];

/// The mode after `event` in `mode` under `guards`: the first matching row,
/// or `None` when no row matches and the mode stays.
#[must_use]
pub fn next(mode: Mode, event: Event, guards: Guards) -> Option<Mode> {
    TRANSITIONS
        .iter()
        .find(|t| t.from == mode && t.event == event && t.guard.holds(guards))
        .map(|t| t.to)
}

#[cfg(test)]
mod tests {
    use super::{Event, Guard, Guards, Mode, TRANSITIONS, next};

    /// Every combination of the three guards.
    fn all_guards() -> impl Iterator<Item = Guards> {
        (0_u8..8).map(|bits| Guards {
            b1: bits & 1 != 0,
            b2: bits & 2 != 0,
            b3: bits & 4 != 0,
        })
    }

    /// The machine of design V1.0 sections 3.2 and 6.1, written out by hand
    /// as a function, independently of `TRANSITIONS`. One arm per design
    /// edge, so arms with the same target stay apart.
    #[allow(clippy::match_same_arms)]
    fn specified(mode: Mode, event: Event, g: Guards) -> Mode {
        use Event as E;
        use Mode as M;
        match (mode, event) {
            (M::EmergencyStop, E::Standstill) => M::SafeStop,
            (M::EmergencyStop, _) => M::EmergencyStop,
            (_, E::Blind) => M::EmergencyStop,
            (M::Boot, E::Booted) => M::SelfTest,
            (M::SelfTest, E::SelfTestPassed) => M::Standby,
            (M::Standby, E::Engaged) => M::AdsActive,
            (M::AdsActive | M::Degraded, E::HpcLost) if g.b2 => M::LaneKeepHold,
            (M::AdsActive | M::Degraded, E::HpcLost) => M::MrmPrepare,
            (M::AdsActive, E::Degrade) if g.b1 => M::Degraded,
            (M::AdsActive, E::Degrade) | (M::Degraded, E::OddExhausted) => M::MrmPrepare,
            (M::Degraded, E::OddRestored) if g.b1 => M::AdsActive,
            (M::LaneKeepHold, E::HpcRequalified) => M::AdsActive,
            (M::LaneKeepHold, E::HoldExpired) if g.b3 => M::MrmPrepare,
            (M::LaneKeepHold, E::HoldExpired | E::LaneLost) => M::EmergencyStop,
            (M::MrmPrepare, E::Staged) => M::MrmExecute,
            (M::MrmPrepare | M::MrmExecute, E::Standstill) => M::MrmComplete,
            (M::MrmComplete, E::Secured) => M::SafeStop,
            _ => mode,
        }
    }

    #[test]
    fn exhaustive_transition_table() {
        let mut checked = 0;
        for mode in Mode::ALL {
            for event in Event::ALL {
                for guards in all_guards() {
                    let actual = next(mode, event, guards).unwrap_or(mode);
                    assert_eq!(
                        actual,
                        specified(mode, event, guards),
                        "{} on {event:?} with {guards:?}",
                        mode.name()
                    );
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 11 * 14 * 8);
    }

    #[test]
    fn at_most_one_row_fires_for_any_mode_event_and_guards() {
        for mode in Mode::ALL {
            for event in Event::ALL {
                for guards in all_guards() {
                    let firing = TRANSITIONS
                        .iter()
                        .filter(|t| t.from == mode && t.event == event && t.guard.holds(guards))
                        .count();
                    assert!(firing <= 1, "{} on {event:?} with {guards:?}", mode.name());
                }
            }
        }
    }

    #[test]
    fn emergency_stop_is_reachable_from_every_state_with_no_guard() {
        for mode in Mode::ALL.into_iter().filter(|m| *m != Mode::EmergencyStop) {
            let row = TRANSITIONS
                .iter()
                .find(|t| t.from == mode && t.to == Mode::EmergencyStop && t.event == Event::Blind)
                .unwrap_or_else(|| panic!("no B4 row from {}", mode.name()));
            assert_eq!(row.guard, Guard::None, "{}", mode.name());
            for guards in all_guards() {
                assert_eq!(next(mode, Event::Blind, guards), Some(Mode::EmergencyStop));
            }
        }
    }

    #[test]
    fn emergency_stops_only_successor_is_safe_stop() {
        let successors = TRANSITIONS
            .iter()
            .filter(|t| t.from == Mode::EmergencyStop)
            .map(|t| t.to);
        let mut count = 0;
        for to in successors {
            assert_eq!(to, Mode::SafeStop);
            count += 1;
        }
        assert_eq!(count, 1);
    }

    #[test]
    fn no_edge_leads_back_up_out_of_the_stops() {
        let terminal = [
            Mode::MrmPrepare,
            Mode::MrmExecute,
            Mode::MrmComplete,
            Mode::EmergencyStop,
            Mode::SafeStop,
        ];
        for t in TRANSITIONS.iter().filter(|t| terminal.contains(&t.from)) {
            assert!(
                terminal.contains(&t.to),
                "{} -> {}",
                t.from.name(),
                t.to.name()
            );
        }
    }

    #[test]
    fn only_the_two_design_edges_climb_back_to_ads_active() {
        let up: [(Mode, Event); 2] = [
            (Mode::Degraded, Event::OddRestored),
            (Mode::LaneKeepHold, Event::HpcRequalified),
        ];
        for t in TRANSITIONS
            .iter()
            .filter(|t| t.to == Mode::AdsActive && t.from != Mode::Standby)
        {
            assert!(
                up.contains(&(t.from, t.event)),
                "{} -> ADS_ACTIVE",
                t.from.name()
            );
        }
    }

    #[test]
    fn mode_numbers_are_the_message_constants() {
        for (index, mode) in Mode::ALL.iter().enumerate() {
            assert_eq!(usize::from(mode.as_u8()), index);
        }
    }
}
