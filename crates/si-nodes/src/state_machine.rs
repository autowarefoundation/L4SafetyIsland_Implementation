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

//! `N3` `si_state_machine`: the island safety state machine (design V1.0
//! sections 3.2, 5.3 and 6.1, WP0-WP3-SafetyFloor.md section 4).
//!
//! The machine itself is data, [`si_core::island_mode::TRANSITIONS`]. This
//! node turns its inputs into the table's events, tests them in
//! [`Event::ALL`] order (capability loss, then executor loss, then
//! situation, as section 3.2 orders them), and takes the first transition
//! that fires: at most one per step.
//!
//! - **Guards.** The B1, B2 and B3 guards exist and are evaluated from their
//!   inputs, but each is gated by [`StateMachineConfig::guards_available`],
//!   which is all false in WP3 ([`StateMachineConfig::WP3`]). HPC loss then
//!   takes the bounded stop (`MRM_PREPARE`).
//! - **B4.** A `BLACKOUT` verdict is [`Event::Blind`], tested first; its row
//!   exists from every mode and has no guard. Only standstill leaves
//!   `EMERGENCY_STOP`, to `SAFE_STOP`, whatever the other inputs say. `N8`
//!   repeats its latched verdict every cycle, so a verdict whose stop has
//!   been secured in `SAFE_STOP` is served: only a different `BLACKOUT`
//!   verdict re-enters `EMERGENCY_STOP` from there.
//! - **Timers.** `N3` owns the B2 hold budget `T_hold`. Boot, the staging of
//!   the bounded stop and the securing of its standstill each take one step.
//! - **ODD latch.** The road class of the HPC's last declared domain is
//!   latched on entry to `LANE_KEEP_HOLD`, for `v_odd` (section 6.1, `N3`).
//! - **Route state.** `I5` parks only on an unset or arrived route
//!   (Autoware's condition). The island's route state is [`RouteState::Unset`]
//!   in `SAFE_STOP`, where `I5` secures the standstill (section 3.1, B4), and
//!   [`RouteState::Unknown`] in every other mode.

use core::time::Duration;

use si_core::FaultCode;
use si_core::island_mode::{Event, Guards, Mode, next};
use si_hal::Instant;

use crate::StepNode;
use crate::fault_manager::{Severity, Verdict};

/// The node's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateMachineConfig {
    /// B2's hold budget `T_hold` (design V1.0 section 3.1 B2: 8-15 s).
    pub hold_budget: Duration,
    /// Which behaviour guards may open at all. A guard closed here is false
    /// whatever its inputs say.
    pub guards_available: Guards,
}

impl StateMachineConfig {
    /// WP3: every guard stubbed false (WP0-WP3-SafetyFloor.md section 4).
    pub const WP3: Self = Self {
        hold_budget: Duration::from_secs(10),
        guards_available: Guards {
            b1: false,
            b2: false,
            b3: false,
        },
    };
}

/// What one step reads. Booleans are levels, held by the package between
/// messages; `Option`s are the newest message since the previous step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct StateMachineInput {
    /// `N8`'s verdict (D13).
    pub verdict: Option<Verdict>,
    /// The island's self-test passed.
    pub self_test_passed: bool,
    /// The HPC drives in autonomous mode.
    pub engaged: bool,
    /// The vehicle is at standstill.
    pub standstill: bool,
    /// `N16`'s snapshot holds a valid camera corridor (C16; stubbed false in
    /// WP3).
    pub corridor_valid: bool,
    /// `N18` has a verified refuge (D9; WP6).
    pub refuge_available: bool,
    /// `N2` re-qualified the HPC over the confirmation window (D2; WP9).
    pub hpc_requalified: bool,
    /// `N19`: B1's deadline `T_odd` expired with the HPC alive (C24; WP7).
    pub odd_exhausted: bool,
    /// `N19`: the narrower domain held for the recovery window (C24; WP7).
    pub odd_restored: bool,
    /// The road class of the HPC's declared domain (`OddStatus`).
    pub road_class: Option<u8>,
}

/// `IslandState`'s fields that `N3` owns (design V1.0 section 8.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IslandStatus {
    /// The mode.
    pub mode: Mode,
    /// The fault code of the verdict that set the mode, or the last one that
    /// did ([`FaultCode::None`] before any).
    pub fault_code: FaultCode,
    /// The island holds lateral and longitudinal authority.
    pub island_authority: bool,
    /// A sensing blackout was declared in this drive cycle.
    pub blackout: bool,
    /// What is left of `T_hold`; zero outside `LANE_KEEP_HOLD`.
    pub hold_budget_remaining: Duration,
    /// The road class latched on entry to `LANE_KEEP_HOLD`.
    pub latched_road_class: u8,
}

/// The island's route state, for `I5`'s auto-park (Autoware's
/// `autoware_planning_msgs/msg/RouteState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteState {
    /// No route known: `I5` does not park.
    Unknown,
    /// No route: `I5` parks at standstill.
    Unset,
}

impl RouteState {
    /// The route state in `mode`.
    #[must_use]
    pub const fn of(mode: Mode) -> Self {
        match mode {
            Mode::SafeStop => Self::Unset,
            _ => Self::Unknown,
        }
    }
}

/// A transition taken on a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    /// The mode left.
    pub from: Mode,
    /// The event that fired.
    pub event: Event,
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateMachineOutput {
    /// The mode after the step: `IslandMode` to `I2` (D15) and the MRM
    /// request to `I7` (D16).
    pub mode: Mode,
    /// The transition taken on this step, if any.
    pub taken: Option<Taken>,
    /// The guards as this step evaluated them.
    pub guards: Guards,
    /// `IslandState` (badge H).
    pub status: IslandStatus,
    /// The route state to `I5`.
    pub route_state: RouteState,
}

/// The `N3` logic.
#[derive(Clone, Debug)]
pub struct StateMachine {
    config: StateMachineConfig,
    mode: Mode,
    entered_at: Instant,
    verdict: Verdict,
    served_blind: Option<Verdict>,
    fault_code: FaultCode,
    blackout: bool,
    road_class: u8,
    latched_road_class: u8,
}

impl StateMachine {
    /// The node at power-on, in `BOOT`.
    #[must_use]
    pub const fn new(config: StateMachineConfig) -> Self {
        Self {
            config,
            mode: Mode::Boot,
            entered_at: Instant::from_nanos(0),
            verdict: Verdict::NONE,
            served_blind: None,
            fault_code: FaultCode::None,
            blackout: false,
            road_class: 0,
            latched_road_class: 0,
        }
    }

    /// The mode after the last step.
    #[must_use]
    pub const fn mode(&self) -> Mode {
        self.mode
    }

    fn guards(&self, input: &StateMachineInput) -> Guards {
        let available = self.config.guards_available;
        let hpc_alive = self.verdict.severity < Severity::HpcLost;
        Guards {
            b1: available.b1 && hpc_alive,
            b2: available.b2 && input.corridor_valid,
            b3: available.b3 && input.corridor_valid && input.refuge_available,
        }
    }

    fn hold_elapsed(&self, now: Instant) -> Duration {
        Duration::from_nanos(now.checked_nanos_since(self.entered_at).unwrap_or(0))
    }

    fn occurs(&self, event: Event, input: &StateMachineInput, now: Instant) -> bool {
        let severity = self.verdict.severity;
        match event {
            Event::Blind => {
                severity == Severity::Blackout && self.served_blind != Some(self.verdict)
            }
            Event::HpcLost => severity == Severity::HpcLost,
            Event::Degrade => severity == Severity::Degrade,
            Event::LaneLost => !input.corridor_valid,
            Event::OddExhausted => input.odd_exhausted,
            Event::HoldExpired => {
                self.mode == Mode::LaneKeepHold && self.hold_elapsed(now) >= self.config.hold_budget
            }
            Event::HpcRequalified => input.hpc_requalified,
            Event::OddRestored => input.odd_restored,
            Event::SelfTestPassed => input.self_test_passed,
            Event::Engaged => input.engaged && severity == Severity::None,
            Event::Standstill => input.standstill,
            Event::Booted | Event::Staged | Event::Secured => true,
        }
    }

    fn enter(&mut self, to: Mode, event: Event, now: Instant) {
        if matches!(event, Event::Blind | Event::HpcLost | Event::Degrade) {
            self.fault_code = self.verdict.code;
        }
        if to == Mode::LaneKeepHold {
            self.latched_road_class = self.road_class;
        }
        if self.mode == Mode::EmergencyStop && to == Mode::SafeStop {
            self.served_blind = Some(self.verdict);
        }
        self.mode = to;
        self.entered_at = now;
    }

    fn status(&self, now: Instant) -> IslandStatus {
        let hold_budget_remaining = if self.mode == Mode::LaneKeepHold {
            self.config
                .hold_budget
                .saturating_sub(self.hold_elapsed(now))
        } else {
            Duration::ZERO
        };
        IslandStatus {
            mode: self.mode,
            fault_code: self.fault_code,
            island_authority: self.mode.island_has_authority(),
            blackout: self.blackout,
            hold_budget_remaining,
            latched_road_class: self.latched_road_class,
        }
    }
}

impl StepNode for StateMachine {
    type Input = StateMachineInput;
    type Output = StateMachineOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        if let Some(verdict) = input.verdict {
            self.verdict = verdict;
            self.blackout |= verdict.code == FaultCode::SensingBlackout;
        }
        if let Some(road_class) = input.road_class {
            self.road_class = road_class;
        }
        let guards = self.guards(input);
        let from = self.mode;
        let fired = Event::ALL.into_iter().find_map(|event| {
            if !self.occurs(event, input, now) {
                return None;
            }
            next(from, event, guards).map(|to| (event, to))
        });
        let taken = fired.map(|(event, to)| {
            self.enter(to, event, now);
            Taken { from, event }
        });
        StateMachineOutput {
            mode: self.mode,
            taken,
            guards,
            status: self.status(now),
            route_state: RouteState::of(self.mode),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::vec;
    use alloc::vec::Vec;
    use core::time::Duration;

    use si_core::FaultCode;
    use si_core::island_mode::{Event, Guards, Mode};
    use si_hal::Instant;

    use super::{
        RouteState, StateMachine, StateMachineConfig, StateMachineInput, StateMachineOutput,
    };
    use crate::StepNode;
    use crate::fault_manager::{Severity, Verdict};

    const fn ms(ms: u64) -> Instant {
        Instant::from_nanos(ms * 1_000_000)
    }

    const ALL_GUARDS: StateMachineConfig = StateMachineConfig {
        hold_budget: Duration::from_secs(10),
        guards_available: Guards {
            b1: true,
            b2: true,
            b3: true,
        },
    };

    const fn verdict(severity: Severity, code: FaultCode) -> Verdict {
        Verdict { severity, code }
    }

    const BLACKOUT: Option<Verdict> = Some(verdict(Severity::Blackout, FaultCode::SensingBlackout));
    const HPC_LOST: Option<Verdict> = Some(verdict(Severity::HpcLost, FaultCode::HpcLivenessLost));

    struct Bench {
        node: StateMachine,
        t: u64,
        route_states: Vec<(Mode, RouteState)>,
    }

    impl Bench {
        fn new(config: StateMachineConfig) -> Self {
            Self {
                node: StateMachine::new(config),
                t: 0,
                route_states: Vec::new(),
            }
        }

        fn step(&mut self, input: StateMachineInput) -> StateMachineOutput {
            self.t += 10;
            let output = self.node.step(&input, ms(self.t));
            self.route_states.push((output.mode, output.route_state));
            output
        }

        /// Up to `ADS_ACTIVE`, with the corridor as given.
        fn driving(config: StateMachineConfig, corridor_valid: bool) -> Self {
            let mut bench = Self::new(config);
            let input = StateMachineInput {
                self_test_passed: true,
                engaged: true,
                corridor_valid,
                road_class: Some(2),
                ..StateMachineInput::default()
            };
            for _ in 0..3 {
                bench.step(input);
            }
            assert_eq!(bench.node.mode(), Mode::AdsActive);
            bench
        }
    }

    #[test]
    fn boots_through_self_test_and_standby_to_ads_active() {
        let mut bench = Bench::new(StateMachineConfig::WP3);
        let idle = StateMachineInput::default();
        assert_eq!(bench.step(idle).mode, Mode::SelfTest);
        assert_eq!(bench.step(idle).mode, Mode::SelfTest);
        let passed = StateMachineInput {
            self_test_passed: true,
            ..idle
        };
        assert_eq!(bench.step(passed).mode, Mode::Standby);
        assert_eq!(bench.step(passed).mode, Mode::Standby);
        let engaged = StateMachineInput {
            engaged: true,
            ..passed
        };
        let output = bench.step(engaged);
        assert_eq!(output.mode, Mode::AdsActive);
        assert!(!output.status.island_authority);
    }

    #[test]
    fn no_engagement_while_a_fault_is_raised() {
        let mut bench = Bench::new(StateMachineConfig::WP3);
        let input = StateMachineInput {
            self_test_passed: true,
            engaged: true,
            verdict: Some(verdict(Severity::Degrade, FaultCode::TimeBaseInvalid)),
            ..StateMachineInput::default()
        };
        for _ in 0..5 {
            bench.step(input);
        }
        assert_eq!(bench.node.mode(), Mode::Standby);
    }

    #[test]
    fn guards_are_stubbed_false_in_wp3_whatever_the_inputs() {
        let mut bench = Bench::driving(StateMachineConfig::WP3, true);
        let output = bench.step(StateMachineInput {
            corridor_valid: true,
            refuge_available: true,
            ..StateMachineInput::default()
        });
        assert_eq!(output.guards, Guards::default());
    }

    #[test]
    fn hpc_loss_goes_to_the_bounded_stop_in_wp3() {
        let mut bench = Bench::driving(StateMachineConfig::WP3, true);
        let lost = StateMachineInput {
            verdict: HPC_LOST,
            corridor_valid: true,
            ..StateMachineInput::default()
        };
        let output = bench.step(lost);
        assert_eq!(output.mode, Mode::MrmPrepare);
        assert_eq!(output.status.fault_code, FaultCode::HpcLivenessLost);
        assert!(output.status.island_authority);
        let quiet = StateMachineInput::default();
        assert_eq!(bench.step(quiet).mode, Mode::MrmExecute);
        assert_eq!(bench.step(quiet).mode, Mode::MrmExecute);
        let stopped = StateMachineInput {
            standstill: true,
            ..quiet
        };
        assert_eq!(bench.step(stopped).mode, Mode::MrmComplete);
        let output = bench.step(stopped);
        assert_eq!(output.mode, Mode::SafeStop);
        assert_eq!(output.status.fault_code, FaultCode::HpcLivenessLost);
    }

    #[test]
    fn a_degrade_without_b1_goes_to_the_bounded_stop() {
        let mut bench = Bench::driving(StateMachineConfig::WP3, false);
        let output = bench.step(StateMachineInput {
            verdict: Some(verdict(Severity::Degrade, FaultCode::TimeBaseInvalid)),
            ..StateMachineInput::default()
        });
        assert_eq!(output.mode, Mode::MrmPrepare);
    }

    /// Drives a node with every guard available into `mode`.
    fn bench_in(mode: Mode) -> Bench {
        let lane = StateMachineInput {
            corridor_valid: true,
            ..StateMachineInput::default()
        };
        let passed = StateMachineInput {
            self_test_passed: true,
            ..lane
        };
        let lost = StateMachineInput {
            verdict: HPC_LOST,
            ..StateMachineInput::default()
        };
        let stopped = StateMachineInput {
            standstill: true,
            ..StateMachineInput::default()
        };
        let quiet = StateMachineInput::default();
        let (mut bench, path): (Bench, Vec<StateMachineInput>) = match mode {
            Mode::Boot => (Bench::new(ALL_GUARDS), vec![]),
            Mode::SelfTest => (Bench::new(ALL_GUARDS), vec![lane]),
            Mode::Standby => (Bench::new(ALL_GUARDS), vec![lane, passed]),
            Mode::AdsActive => (Bench::driving(ALL_GUARDS, true), vec![]),
            Mode::Degraded => (
                Bench::driving(ALL_GUARDS, true),
                vec![StateMachineInput {
                    verdict: Some(verdict(Severity::Degrade, FaultCode::TimeBaseInvalid)),
                    ..lane
                }],
            ),
            Mode::LaneKeepHold => (
                Bench::driving(ALL_GUARDS, true),
                vec![StateMachineInput {
                    corridor_valid: true,
                    ..lost
                }],
            ),
            Mode::MrmPrepare => (Bench::driving(ALL_GUARDS, true), vec![lost]),
            Mode::MrmExecute => (Bench::driving(ALL_GUARDS, true), vec![lost, quiet]),
            Mode::MrmComplete => (Bench::driving(ALL_GUARDS, true), vec![lost, quiet, stopped]),
            Mode::SafeStop => (
                Bench::driving(ALL_GUARDS, true),
                vec![lost, quiet, stopped, stopped],
            ),
            Mode::EmergencyStop => (
                Bench::driving(ALL_GUARDS, true),
                vec![StateMachineInput {
                    verdict: BLACKOUT,
                    ..quiet
                }],
            ),
        };
        for input in path {
            bench.step(input);
        }
        assert_eq!(bench.node.mode(), mode);
        bench
    }

    #[test]
    fn emergency_stop_is_entered_from_every_state_on_the_step_of_the_blackout() {
        for mode in Mode::ALL {
            let mut bench = bench_in(mode);
            let output = bench.step(StateMachineInput {
                verdict: BLACKOUT,
                ..StateMachineInput::default()
            });
            assert_eq!(output.mode, Mode::EmergencyStop, "from {}", mode.name());
            if mode != Mode::EmergencyStop {
                assert_eq!(
                    output.taken.map(|t| (t.from, t.event)),
                    Some((mode, Event::Blind))
                );
            }
            assert!(output.status.blackout);
            assert_eq!(output.status.fault_code, FaultCode::SensingBlackout);
        }
    }

    #[test]
    fn no_edge_back_up_from_b4_even_if_the_camera_returns() {
        let mut bench = bench_in(Mode::MrmExecute);
        bench.step(StateMachineInput {
            verdict: BLACKOUT,
            ..StateMachineInput::default()
        });
        let everything_back = StateMachineInput {
            verdict: Some(Verdict::NONE),
            self_test_passed: true,
            engaged: true,
            corridor_valid: true,
            refuge_available: true,
            hpc_requalified: true,
            odd_restored: true,
            ..StateMachineInput::default()
        };
        for _ in 0..100 {
            assert_eq!(bench.step(everything_back).mode, Mode::EmergencyStop);
        }
        let stopped = StateMachineInput {
            standstill: true,
            ..everything_back
        };
        assert_eq!(bench.step(stopped).mode, Mode::SafeStop);
        for _ in 0..100 {
            assert_eq!(bench.step(stopped).mode, Mode::SafeStop);
            assert_eq!(bench.step(everything_back).mode, Mode::SafeStop);
        }
    }

    #[test]
    fn a_secured_blackout_does_not_pull_safe_stop_back_and_a_new_one_does() {
        let mut bench = Bench::driving(StateMachineConfig::WP3, false);
        let blackout = StateMachineInput {
            verdict: BLACKOUT,
            ..StateMachineInput::default()
        };
        assert_eq!(bench.step(blackout).mode, Mode::EmergencyStop);
        let stopped = StateMachineInput {
            standstill: true,
            ..blackout
        };
        assert_eq!(bench.step(stopped).mode, Mode::SafeStop);
        for _ in 0..100 {
            assert_eq!(bench.step(stopped).mode, Mode::SafeStop);
        }
        let other = StateMachineInput {
            verdict: Some(verdict(Severity::Blackout, FaultCode::ActuatorNotTracking)),
            standstill: true,
            ..StateMachineInput::default()
        };
        assert_eq!(bench.step(other).mode, Mode::EmergencyStop);
        assert_eq!(bench.step(other).mode, Mode::SafeStop);
        assert_eq!(bench.step(other).mode, Mode::SafeStop);
    }

    #[test]
    fn b2_holds_the_lane_and_hands_back_when_its_guard_opens() {
        let mut bench = Bench::driving(ALL_GUARDS, true);
        let lane = StateMachineInput {
            verdict: HPC_LOST,
            corridor_valid: true,
            ..StateMachineInput::default()
        };
        let output = bench.step(lane);
        assert_eq!(output.mode, Mode::LaneKeepHold);
        assert_eq!(output.status.latched_road_class, 2);
        assert_eq!(output.status.hold_budget_remaining, Duration::from_secs(10));
        let output = bench.step(lane);
        assert_eq!(
            output.status.hold_budget_remaining,
            Duration::from_millis(9_990)
        );
        let output = bench.step(StateMachineInput {
            hpc_requalified: true,
            ..lane
        });
        assert_eq!(output.mode, Mode::AdsActive);
        assert_eq!(output.status.hold_budget_remaining, Duration::ZERO);
    }

    #[test]
    fn b2_forks_at_t_hold_on_the_b3_guard() {
        for (refuge, expected) in [(true, Mode::MrmPrepare), (false, Mode::EmergencyStop)] {
            let mut bench = bench_in(Mode::LaneKeepHold);
            let lane = StateMachineInput {
                verdict: HPC_LOST,
                corridor_valid: true,
                refuge_available: refuge,
                ..StateMachineInput::default()
            };
            let mut mode = Mode::LaneKeepHold;
            let mut steps = 0;
            while mode == Mode::LaneKeepHold {
                mode = bench.step(lane).mode;
                steps += 1;
            }
            assert_eq!(mode, expected);
            assert_eq!(steps, 1_000, "T_hold of 10 s at 10 ms");
        }
    }

    #[test]
    fn b2_losing_the_lane_is_b4() {
        let mut bench = bench_in(Mode::LaneKeepHold);
        let output = bench.step(StateMachineInput {
            verdict: HPC_LOST,
            ..StateMachineInput::default()
        });
        assert_eq!(output.mode, Mode::EmergencyStop);
        assert_eq!(output.taken.map(|t| t.event), Some(Event::LaneLost));
    }

    #[test]
    fn route_state_is_unset_in_safe_stop_and_unknown_in_every_other_mode() {
        for mode in Mode::ALL {
            let expected = if mode == Mode::SafeStop {
                RouteState::Unset
            } else {
                RouteState::Unknown
            };
            assert_eq!(RouteState::of(mode), expected, "in {}", mode.name());
        }
    }

    #[test]
    fn every_step_outputs_the_route_state_of_its_mode() {
        let mut stepped = Vec::new();
        for mode in Mode::ALL {
            let mut bench = bench_in(mode);
            bench.step(StateMachineInput {
                standstill: true,
                ..StateMachineInput::default()
            });
            for (mode, route_state) in bench.route_states {
                assert_eq!(route_state, RouteState::of(mode), "in {}", mode.name());
                if !stepped.contains(&mode) {
                    stepped.push(mode);
                }
            }
        }
        for mode in Mode::ALL {
            assert!(
                mode == Mode::Boot || stepped.contains(&mode),
                "{} not stepped",
                mode.name()
            );
        }
    }

    #[test]
    fn route_state_follows_the_mode_on_the_step_of_every_transition() {
        let mut bench = Bench::driving(StateMachineConfig::WP3, false);
        let blackout = StateMachineInput {
            verdict: BLACKOUT,
            ..StateMachineInput::default()
        };
        let output = bench.step(blackout);
        assert_eq!(output.mode, Mode::EmergencyStop);
        assert_eq!(output.route_state, RouteState::Unknown);
        let stopped = StateMachineInput {
            standstill: true,
            ..blackout
        };
        let output = bench.step(stopped);
        assert_eq!(output.mode, Mode::SafeStop);
        assert_eq!(output.route_state, RouteState::Unset);
        let other = StateMachineInput {
            verdict: Some(verdict(Severity::Blackout, FaultCode::ActuatorNotTracking)),
            ..StateMachineInput::default()
        };
        let output = bench.step(other);
        assert_eq!(output.mode, Mode::EmergencyStop);
        assert_eq!(output.taken.map(|t| t.from), Some(Mode::SafeStop));
        assert_eq!(output.route_state, RouteState::Unknown);
    }
}
