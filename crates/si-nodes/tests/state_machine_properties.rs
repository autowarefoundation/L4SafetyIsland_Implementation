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

//! Property tests of `N3` `si_state_machine` over random fault sequences
//! (issue #31): random verdicts, vehicle and guard inputs at every step, with
//! the WP3 guards and with every guard available.

use core::time::Duration;

use proptest::prelude::*;
use si_core::FaultCode;
use si_core::island_mode::{Guards, Mode, TRANSITIONS};
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{Severity, Verdict};
use si_nodes::state_machine::{
    StateMachine, StateMachineConfig, StateMachineInput, StopReply, StopRequestConfig,
};

/// The stops: once entered, nothing above them comes back.
const STOPS: [Mode; 5] = [
    Mode::MrmPrepare,
    Mode::MrmExecute,
    Mode::MrmComplete,
    Mode::EmergencyStop,
    Mode::SafeStop,
];

fn verdicts() -> impl Strategy<Value = Option<Verdict>> {
    let verdict = |severity, code| Some(Verdict { severity, code });
    prop_oneof![
        12 => Just(None),
        2 => Just(Some(Verdict::NONE)),
        1 => Just(verdict(Severity::Degrade, FaultCode::TimeBaseInvalid)),
        1 => Just(verdict(Severity::HpcLost, FaultCode::HpcLivenessLost)),
        1 => Just(verdict(Severity::HpcLost, FaultCode::FsiSocError)),
        1 => Just(verdict(Severity::Blackout, FaultCode::SensingBlackout)),
        1 => Just(verdict(Severity::Blackout, FaultCode::ActuatorNotTracking)),
    ]
}

fn stop_replies() -> impl Strategy<Value = Option<StopReply>> {
    prop_oneof![
        8 => Just(None),
        1 => Just(Some(StopReply::Accepted)),
        1 => Just(Some(StopReply::Refused)),
        1 => Just(Some(StopReply::Unanswered)),
    ]
}

prop_compose! {
    fn inputs()(
        verdict in verdicts(),
        flags in any::<u16>(),
        road_class in proptest::option::of(0_u8..3),
        stop_reply in stop_replies(),
    ) -> StateMachineInput {
        let bit = |n: u32| flags & (1 << n) != 0;
        StateMachineInput {
            verdict,
            self_test_passed: bit(0) || bit(1),
            engaged: bit(2) || bit(3),
            standstill: bit(4) && bit(5),
            corridor_valid: bit(6) || bit(7),
            refuge_available: bit(8),
            hpc_requalified: bit(9) && bit(10),
            odd_exhausted: bit(11) && bit(12),
            odd_restored: bit(13) && bit(14),
            road_class,
            stop_reply,
        }
    }
}

fn configs() -> impl Strategy<Value = StateMachineConfig> {
    (any::<[bool; 3]>(), 1_u64..200, 1_u64..20, 0_u8..5).prop_map(
        |([b1, b2, b3], hold_ms, timeout_ticks, attempts)| StateMachineConfig {
            hold_budget: Duration::from_millis(hold_ms * 10),
            guards_available: Guards { b1, b2, b3 },
            stop_request: StopRequestConfig {
                timeout: Duration::from_millis(timeout_ticks * 10),
                attempts,
            },
        },
    )
}

fn run(config: StateMachineConfig, sequence: &[StateMachineInput]) -> Vec<Mode> {
    let mut node = StateMachine::new(config);
    sequence
        .iter()
        .enumerate()
        .map(|(i, input)| {
            let at = Instant::from_nanos((i as u64 + 1) * 10_000_000);
            node.step(input, at).mode
        })
        .collect()
}

fn check_sequence(config: StateMachineConfig, sequence: &[StateMachineInput]) {
    let mut node = StateMachine::new(config);
    let mut held = Verdict::NONE;
    let mut before = Mode::Boot;
    let mut seen_b4 = false;
    let mut seen_stop = false;
    let mut requests_this_entry = 0_u8;
    for (i, input) in sequence.iter().enumerate() {
        let previous = held;
        if let Some(verdict) = input.verdict {
            held = verdict;
        }
        let at = Instant::from_nanos((i as u64 + 1) * 10_000_000);
        let output = node.step(input, at);
        let after = output.mode;

        match output.taken {
            Some(taken) => {
                assert_eq!(taken.from, before);
                assert!(
                    TRANSITIONS.iter().any(|t| t.from == before
                        && t.to == after
                        && t.event == taken.event
                        && t.guard.holds(output.guards)),
                    "{} -> {} on {:?} is no row",
                    before.name(),
                    after.name(),
                    taken.event
                );
            }
            None => assert_eq!(after, before, "a mode change without a transition"),
        }

        if held.severity == Severity::Blackout
            && !matches!(before, Mode::EmergencyStop | Mode::SafeStop)
        {
            assert_eq!(after, Mode::EmergencyStop, "B4 from {}", before.name());
        }
        if before == Mode::SafeStop && input.verdict.is_none_or(|v| v == previous) {
            assert_eq!(
                after,
                Mode::SafeStop,
                "SAFE_STOP left on a repeated verdict"
            );
        }
        if before == Mode::EmergencyStop && after != Mode::EmergencyStop {
            assert_eq!(after, Mode::SafeStop);
            assert!(input.standstill, "EMERGENCY_STOP left before standstill");
        }
        if seen_b4 {
            assert!(
                matches!(after, Mode::EmergencyStop | Mode::SafeStop),
                "{} after B4",
                after.name()
            );
        }
        if seen_stop {
            assert!(STOPS.contains(&after), "{} after a stop", after.name());
        }
        if !config.guards_available.b1 {
            assert_ne!(after, Mode::Degraded, "B1 entered with its guard stubbed");
        }
        if !config.guards_available.b2 {
            assert_ne!(
                after,
                Mode::LaneKeepHold,
                "B2 entered with its guard stubbed"
            );
        }
        if output.request_stop {
            assert_eq!(after, Mode::SafeStop, "a stop request in {}", after.name());
        }
        if after == Mode::SafeStop && before != Mode::SafeStop {
            requests_this_entry = 0;
            assert_eq!(
                output.request_stop,
                config.stop_request.attempts > 0,
                "no stop request on entry"
            );
        }
        requests_this_entry += u8::from(output.request_stop);
        assert!(
            requests_this_entry <= config.stop_request.attempts,
            "more stop requests than the bound"
        );
        seen_b4 |= after == Mode::EmergencyStop;
        seen_stop |= STOPS.contains(&after);
        before = after;
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn wp3_machine_over_random_fault_sequences(
        sequence in proptest::collection::vec(inputs(), 1..300),
    ) {
        check_sequence(StateMachineConfig::WP3, &sequence);
    }

    #[test]
    fn machine_with_any_guards_over_random_fault_sequences(
        config in configs(),
        sequence in proptest::collection::vec(inputs(), 1..600),
    ) {
        check_sequence(config, &sequence);
    }

    #[test]
    fn the_machine_is_deterministic(
        config in configs(),
        sequence in proptest::collection::vec(inputs(), 1..200),
    ) {
        prop_assert_eq!(run(config, &sequence), run(config, &sequence));
    }
}
