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

//! `N2` `si_hpc_supervisor`: HPC liveness and availability (design V1.0
//! sections 6.1 and 9.2, WP0-WP3-SafetyFloor.md section 3).
//!
//! The node decides whether the HPC is alive and in time, and from that the
//! island-local `OperationModeAvailability` that `I7` acts on (D1). It reports
//! `HPC_LIVENESS_LOST` and `HPC_COMMAND_INVALID` to `N8` (D3).
//!
//! - **Liveness.** A heartbeat is fresh when its sequence advanced and its
//!   latency (arrival minus stamp) is within its budget. The HPC is alive
//!   while the last fresh heartbeat arrived less than the heartbeat timeout
//!   ago. A repeated, stuck or late heartbeat does not refresh liveness, and
//!   a single one does not trip it either.
//! - **Streams.** Each supervised topic has a gap budget (its minimum rate)
//!   and a latency budget. A stream is in contract while its last in-budget
//!   frame arrived less than the gap budget ago.
//! - **Availability.** After boot and after every loss the HPC must stay
//!   alive and in contract for the qualification window before `autonomous`
//!   is offered again, so a returning HPC does not flap the verdict.
//!
//! A fault is reported once per episode, on the step that enters it, and only
//! for an HPC that was available before: an HPC still coming up at boot is
//! not a fault. Compliance supervision (WP7) and the recovery verdict to `N3`
//! (D2, WP9) are not part of this node yet.

use core::time::Duration;

use si_core::FaultCode;
use si_hal::Instant;

use crate::StepNode;

/// The budgets of one supervised stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamBudget {
    /// The longest silence the stream may keep: its minimum rate.
    pub max_gap: Duration,
    /// The longest a frame may take from its stamp to its arrival.
    pub max_latency: Duration,
}

/// The node's parameters, with `N` supervised streams besides the heartbeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HpcSupervisorConfig<const N: usize> {
    /// Silence after the last fresh heartbeat that declares the HPC lost.
    pub heartbeat_timeout: Duration,
    /// The latency budget of a heartbeat.
    pub heartbeat_max_latency: Duration,
    /// How long the HPC must stay alive and in contract before `autonomous`
    /// is offered, at boot and after a loss.
    pub qualification_window: Duration,
    /// The supervised streams.
    pub streams: [StreamBudget; N],
}

/// When a frame arrived and what its stamp said, on the island's time base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrival {
    /// When the island received the frame.
    pub at: Instant,
    /// The frame's stamp on the island's time base, or `None` while the time
    /// base is not valid: then the latency is not checked.
    pub stamp: Option<Instant>,
}

impl Arrival {
    fn within(&self, max_latency: Duration) -> bool {
        self.stamp.is_none_or(|stamp| {
            let latency = self.at.checked_nanos_since(stamp).unwrap_or(0);
            u128::from(latency) <= max_latency.as_nanos()
        })
    }
}

/// One heartbeat (`HpcHeartbeat`, B7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeartbeatSample {
    /// Its arrival.
    pub arrival: Arrival,
    /// Its sequence counter.
    pub sequence: u32,
}

/// What one step reads: the newest heartbeat and the newest frame of each
/// stream that arrived since the previous step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HpcSupervisorInput<const N: usize> {
    /// The newest heartbeat, if one arrived.
    pub heartbeat: Option<HeartbeatSample>,
    /// The newest frame of each stream, in the order of
    /// [`HpcSupervisorConfig::streams`].
    pub streams: [Option<Arrival>; N],
}

impl<const N: usize> Default for HpcSupervisorInput<N> {
    fn default() -> Self {
        Self {
            heartbeat: None,
            streams: [None; N],
        }
    }
}

/// The node's verdict on the HPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpcState {
    /// No fresh heartbeat since boot.
    Unknown,
    /// Alive and in contract, for less than the qualification window.
    Qualifying {
        /// When the HPC became alive and in contract.
        since: Instant,
    },
    /// Alive and in contract for at least the qualification window.
    Available,
    /// Alive, but a stream is out of contract.
    Invalid,
    /// Heartbeat timeout.
    Lost,
}

/// The island-local `OperationModeAvailability` (D1), field for field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Availability {
    /// The HPC can drive.
    pub autonomous: bool,
    /// Stop mode: `I5` runs on the island.
    pub stop: bool,
    /// Local manual control: `N23`, not on the island yet.
    pub local: bool,
    /// Remote control: `N21`, not on the island yet.
    pub remote: bool,
    /// Emergency stop: `I6` runs on the island.
    pub emergency_stop: bool,
    /// Comfortable stop: planned on the HPC, so never offered by the island.
    pub comfortable_stop: bool,
    /// Pull over: `N18`, not on the island yet.
    pub pull_over: bool,
}

impl Availability {
    const fn with_autonomous(autonomous: bool) -> Self {
        Self {
            autonomous,
            stop: true,
            local: false,
            remote: false,
            emergency_stop: true,
            comfortable_stop: false,
            pull_over: false,
        }
    }
}

/// The faults raised on one step, at most one of each code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RaisedFaults {
    /// `HPC_LIVENESS_LOST` was raised.
    pub liveness_lost: bool,
    /// `HPC_COMMAND_INVALID` was raised.
    pub command_invalid: bool,
}

impl RaisedFaults {
    /// The raised codes, in table order.
    pub fn codes(self) -> impl Iterator<Item = FaultCode> {
        [
            (self.liveness_lost, FaultCode::HpcLivenessLost),
            (self.command_invalid, FaultCode::HpcCommandInvalid),
        ]
        .into_iter()
        .filter_map(|(raised, code)| raised.then_some(code))
    }
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HpcSupervisorOutput {
    /// The verdict after this step.
    pub state: HpcState,
    /// The availability to publish, every step.
    pub availability: Availability,
    /// The faults to report to `N8` on this step.
    pub raised: RaisedFaults,
}

/// The `N2` logic.
#[derive(Clone, Debug)]
pub struct HpcSupervisor<const N: usize> {
    config: HpcSupervisorConfig<N>,
    state: HpcState,
    last_sequence: Option<u32>,
    last_fresh_heartbeat: Option<Instant>,
    last_good_frame: [Option<Instant>; N],
    ever_available: bool,
    reported: RaisedFaults,
}

impl<const N: usize> HpcSupervisor<N> {
    /// The node at boot.
    #[must_use]
    pub const fn new(config: HpcSupervisorConfig<N>) -> Self {
        Self {
            config,
            state: HpcState::Unknown,
            last_sequence: None,
            last_fresh_heartbeat: None,
            last_good_frame: [None; N],
            ever_available: false,
            reported: RaisedFaults {
                liveness_lost: false,
                command_invalid: false,
            },
        }
    }

    /// The verdict after the last step.
    #[must_use]
    pub const fn state(&self) -> HpcState {
        self.state
    }

    fn alive(&self, now: Instant) -> bool {
        self.last_fresh_heartbeat
            .is_some_and(|at| elapsed(now, at) < self.config.heartbeat_timeout)
    }

    fn take_heartbeat(&mut self, heartbeat: &HeartbeatSample) {
        // Once the loss is declared the HPC may have restarted its counter, so
        // any sequence but the last one starts a new count.
        let restarted = self.state == HpcState::Lost;
        let advanced = self.last_sequence.is_none_or(|last| {
            let step = heartbeat.sequence.wrapping_sub(last);
            step != 0 && (restarted || step <= u32::MAX / 2)
        });
        if advanced && heartbeat.arrival.within(self.config.heartbeat_max_latency) {
            self.last_sequence = Some(heartbeat.sequence);
            self.last_fresh_heartbeat = Some(heartbeat.arrival.at);
        }
    }

    fn streams_in_contract(&self, now: Instant) -> bool {
        self.last_good_frame
            .iter()
            .zip(&self.config.streams)
            .all(|(last, budget)| last.is_some_and(|at| elapsed(now, at) < budget.max_gap))
    }

    fn next_state(&self, now: Instant) -> HpcState {
        if !self.alive(now) {
            return if self.last_fresh_heartbeat.is_some() {
                HpcState::Lost
            } else {
                HpcState::Unknown
            };
        }
        if !self.streams_in_contract(now) {
            return HpcState::Invalid;
        }
        let since = match self.state {
            HpcState::Available => return HpcState::Available,
            HpcState::Qualifying { since } => since,
            HpcState::Unknown | HpcState::Invalid | HpcState::Lost => now,
        };
        if elapsed(now, since) >= self.config.qualification_window {
            HpcState::Available
        } else {
            HpcState::Qualifying { since }
        }
    }
}

impl<const N: usize> StepNode for HpcSupervisor<N> {
    type Input = HpcSupervisorInput<N>;
    type Output = HpcSupervisorOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        if let Some(heartbeat) = &input.heartbeat {
            self.take_heartbeat(heartbeat);
        }
        for ((frame, last), budget) in input
            .streams
            .iter()
            .zip(&mut self.last_good_frame)
            .zip(&self.config.streams)
        {
            if let Some(frame) = frame.filter(|frame| frame.within(budget.max_latency)) {
                *last = Some(frame.at);
            }
        }

        self.state = self.next_state(now);
        let mut raised = RaisedFaults::default();
        match self.state {
            HpcState::Available => {
                self.ever_available = true;
                self.reported = RaisedFaults::default();
            }
            HpcState::Lost if self.ever_available && !self.reported.liveness_lost => {
                self.reported.liveness_lost = true;
                raised.liveness_lost = true;
            }
            HpcState::Invalid if self.ever_available && !self.reported.command_invalid => {
                self.reported.command_invalid = true;
                raised.command_invalid = true;
            }
            _ => {}
        }

        HpcSupervisorOutput {
            state: self.state,
            availability: Availability::with_autonomous(self.state == HpcState::Available),
            raised,
        }
    }
}

fn elapsed(now: Instant, since: Instant) -> Duration {
    Duration::from_nanos(now.checked_nanos_since(since).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::vec;
    use alloc::vec::Vec;
    use core::time::Duration;

    use si_core::FaultCode;
    use si_hal::Instant;

    use super::{
        Arrival, HeartbeatSample, HpcState, HpcSupervisor, HpcSupervisorConfig, HpcSupervisorInput,
        HpcSupervisorOutput, StreamBudget,
    };
    use crate::StepNode;

    const fn us(us: u64) -> Instant {
        Instant::from_nanos(us * 1_000)
    }

    const fn ms(ms: u64) -> Instant {
        us(ms * 1_000)
    }

    /// Test values: a 100 Hz heartbeat with the budgets of design V1.0
    /// sections 8.1 and 9.2, and one 10 Hz stream.
    const CONFIG: HpcSupervisorConfig<1> = HpcSupervisorConfig {
        heartbeat_timeout: Duration::from_millis(30),
        heartbeat_max_latency: Duration::from_millis(20),
        qualification_window: Duration::from_millis(100),
        streams: [StreamBudget {
            max_gap: Duration::from_millis(300),
            max_latency: Duration::from_millis(300),
        }],
    };

    fn beat(at: Instant, sequence: u32) -> HeartbeatSample {
        HeartbeatSample {
            arrival: Arrival {
                at,
                stamp: Some(at),
            },
            sequence,
        }
    }

    /// Drives the node at a fixed tick with a 100 Hz heartbeat and a 10 Hz
    /// stream, each of which the test can silence or alter.
    struct Bench {
        node: HpcSupervisor<1>,
        sequence: u32,
        outputs: Vec<(Instant, HpcSupervisorOutput)>,
    }

    impl Bench {
        fn new() -> Self {
            Self::with(CONFIG)
        }

        fn with(config: HpcSupervisorConfig<1>) -> Self {
            Self {
                node: HpcSupervisor::new(config),
                sequence: 0,
                outputs: Vec::new(),
            }
        }

        fn step(&mut self, now: Instant, input: HpcSupervisorInput<1>) -> HpcSupervisorOutput {
            let output = self.node.step(&input, now);
            self.outputs.push((now, output));
            output
        }

        /// Healthy traffic, ticking every 10 ms from `from` to `to`
        /// inclusive: a heartbeat on every tick, the stream every 100 ms.
        fn healthy(&mut self, from: u64, to: u64) -> HpcSupervisorOutput {
            let mut last = None;
            let mut t = from;
            while t <= to {
                self.sequence = self.sequence.wrapping_add(1);
                let input = HpcSupervisorInput {
                    heartbeat: Some(beat(ms(t), self.sequence)),
                    streams: [(t % 100 == 0).then_some(Arrival {
                        at: ms(t),
                        stamp: Some(ms(t)),
                    })],
                };
                last = Some(self.step(ms(t), input));
                t += 10;
            }
            last.expect("at least one step")
        }

        /// Ticks every 10 ms from `from` to `to` inclusive with no traffic.
        fn silent(&mut self, from: u64, to: u64) -> HpcSupervisorOutput {
            let mut last = None;
            let mut t = from;
            while t <= to {
                last = Some(self.step(ms(t), HpcSupervisorInput::default()));
                t += 10;
            }
            last.expect("at least one step")
        }

        fn raised(&self, code: FaultCode) -> Vec<Instant> {
            self.outputs
                .iter()
                .filter(|(_, output)| output.raised.codes().any(|c| c == code))
                .map(|(at, _)| *at)
                .collect()
        }

        /// Up and available at 200 ms, the last heartbeat at 200 ms.
        fn available() -> Self {
            let mut bench = Self::new();
            assert_eq!(bench.healthy(0, 200).state, HpcState::Available);
            bench
        }
    }

    #[test]
    fn availability_is_published_with_the_hpc_silent_from_boot() {
        let mut bench = Bench::new();
        for t in (0..=1_000).step_by(10) {
            let output = bench.step(ms(t), HpcSupervisorInput::default());
            assert_eq!(output.state, HpcState::Unknown);
            assert!(!output.availability.autonomous);
            assert!(output.availability.emergency_stop && output.availability.stop);
            assert!(!output.availability.comfortable_stop && !output.availability.pull_over);
            assert_eq!(output.raised.codes().count(), 0);
        }
    }

    /// The configuration `N2` runs with when a parameter is missing: the
    /// window never ends.
    #[test]
    fn a_window_that_never_ends_never_offers_autonomous() {
        let mut bench = Bench::with(HpcSupervisorConfig {
            qualification_window: Duration::MAX,
            ..CONFIG
        });
        bench.healthy(0, 5_000);
        assert!(matches!(bench.node.state(), HpcState::Qualifying { .. }));
        bench.silent(5_010, 5_100);
        assert_eq!(bench.node.state(), HpcState::Lost);
        assert!(bench.outputs.iter().all(|(_, o)| !o.availability.autonomous
            && o.availability.stop
            && o.availability.emergency_stop));
    }

    #[test]
    fn the_step_that_declares_the_loss_withdraws_autonomous() {
        let mut bench = Bench::available();
        bench.silent(210, 300);
        let first_without = bench
            .outputs
            .iter()
            .find(|(at, o)| *at > ms(200) && !o.availability.autonomous)
            .map(|(at, _)| *at);
        assert_eq!(first_without, Some(ms(230)));
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), vec![ms(230)]);
    }

    #[test]
    fn qualifies_for_the_window_before_offering_autonomous() {
        let mut bench = Bench::new();
        let output = bench.healthy(0, 0);
        assert_eq!(output.state, HpcState::Qualifying { since: ms(0) });
        assert!(!bench.healthy(10, 90).availability.autonomous);
        let output = bench.healthy(100, 100);
        assert_eq!(output.state, HpcState::Available);
        assert!(output.availability.autonomous);
        assert_eq!(output.raised.codes().count(), 0);
    }

    #[test]
    fn a_zero_window_offers_autonomous_on_the_first_healthy_step() {
        let mut bench = Bench::with(HpcSupervisorConfig {
            qualification_window: Duration::ZERO,
            ..CONFIG
        });
        assert_eq!(bench.healthy(0, 0).state, HpcState::Available);
    }

    #[test]
    fn heartbeat_timeout_at_its_budget_edge() {
        let mut bench = Bench::available();
        let input = HpcSupervisorInput::default();
        let output = bench.step(Instant::from_nanos(ms(230).as_nanos() - 1), input);
        assert_eq!(output.state, HpcState::Available, "1 ns inside the budget");
        let output = bench.step(ms(230), input);
        assert_eq!(output.state, HpcState::Lost, "on the budget");
        assert!(!output.availability.autonomous);
        assert!(output.raised.liveness_lost);
    }

    #[test]
    fn three_missed_heartbeats_are_detected_within_30_ms_at_every_tick_phase() {
        // Heartbeats arrive every 10 ms up to 200 ms, so the first miss is the
        // one due at 210 ms. The 10 ms tick runs at every phase against them.
        for phase_us in (0..10_000).step_by(250) {
            let mut node = HpcSupervisor::new(CONFIG);
            let mut delivered = 0;
            let mut detected = None;
            let mut tick = phase_us;
            while detected.is_none() && tick < 400_000 {
                let newest = (tick / 10_000).min(20);
                let mut input = HpcSupervisorInput {
                    heartbeat: None,
                    streams: [Some(Arrival {
                        at: us(tick),
                        stamp: Some(us(tick)),
                    })],
                };
                if newest >= delivered {
                    let sequence = u32::try_from(newest).expect("small") + 1;
                    input.heartbeat = Some(beat(ms(newest * 10), sequence));
                    delivered = newest + 1;
                }
                if node.step(&input, us(tick)).raised.liveness_lost {
                    detected = Some(tick);
                }
                tick += 10_000;
            }
            let detected = detected.expect("loss detected");
            assert!(
                detected - 210_000 <= 30_000,
                "phase {phase_us} us: detected {detected} us"
            );
        }
    }

    #[test]
    fn a_single_late_heartbeat_does_not_flap() {
        let mut bench = Bench::available();
        // The beat due at 210 ms arrives at 229 ms, the next ones on time.
        bench.silent(210, 220);
        bench.sequence += 1;
        let late = bench.sequence;
        let output = bench.step(
            ms(229),
            HpcSupervisorInput {
                heartbeat: Some(beat(ms(229), late)),
                ..HpcSupervisorInput::default()
            },
        );
        assert_eq!(output.state, HpcState::Available);
        let output = bench.healthy(230, 400);
        assert_eq!(output.state, HpcState::Available);
        assert!(
            bench
                .outputs
                .iter()
                .filter(|(at, _)| *at >= ms(200))
                .all(|(_, o)| o.availability.autonomous)
        );
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), []);
    }

    #[test]
    fn a_single_stale_heartbeat_does_not_flap() {
        let mut bench = Bench::available();
        bench.sequence += 1;
        let stale = HeartbeatSample {
            arrival: Arrival {
                at: ms(210),
                stamp: Some(ms(180)),
            },
            sequence: bench.sequence,
        };
        let output = bench.step(
            ms(210),
            HpcSupervisorInput {
                heartbeat: Some(stale),
                ..HpcSupervisorInput::default()
            },
        );
        assert_eq!(output.state, HpcState::Available);
        assert_eq!(bench.healthy(220, 400).state, HpcState::Available);
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), []);
    }

    #[test]
    fn heartbeat_latency_at_its_budget_edge() {
        let config = HpcSupervisorConfig {
            qualification_window: Duration::ZERO,
            ..CONFIG
        };
        let stream = [Some(Arrival {
            at: ms(0),
            stamp: Some(ms(0)),
        })];
        let input = |at: Instant| HpcSupervisorInput {
            heartbeat: Some(HeartbeatSample {
                arrival: Arrival {
                    at,
                    stamp: Some(ms(0)),
                },
                sequence: 1,
            }),
            streams: stream,
        };
        let on_budget = ms(20);
        let mut node = HpcSupervisor::new(config);
        assert_eq!(
            node.step(&input(on_budget), on_budget).state,
            HpcState::Available
        );
        let over_budget = Instant::from_nanos(ms(20).as_nanos() + 1);
        let mut node = HpcSupervisor::new(config);
        assert_eq!(
            node.step(&input(over_budget), over_budget).state,
            HpcState::Unknown
        );
    }

    #[test]
    fn persistently_stale_heartbeats_are_a_lost_heartbeat() {
        let mut bench = Bench::available();
        for t in (210..=300).step_by(10) {
            bench.sequence += 1;
            let stale = HeartbeatSample {
                arrival: Arrival {
                    at: ms(t),
                    stamp: Some(ms(t - 25)),
                },
                sequence: bench.sequence,
            };
            bench.step(
                ms(t),
                HpcSupervisorInput {
                    heartbeat: Some(stale),
                    ..HpcSupervisorInput::default()
                },
            );
        }
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), vec![ms(230)]);
    }

    #[test]
    fn a_frozen_heartbeat_is_a_lost_heartbeat() {
        let mut bench = Bench::available();
        let frozen = bench.sequence;
        for t in (210..=300).step_by(10) {
            bench.step(
                ms(t),
                HpcSupervisorInput {
                    heartbeat: Some(beat(ms(t), frozen)),
                    ..HpcSupervisorInput::default()
                },
            );
        }
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), vec![ms(230)]);
        assert_eq!(bench.node.state(), HpcState::Lost);
    }

    #[test]
    fn a_sequence_going_backwards_is_not_fresh() {
        let mut bench = Bench::available();
        for t in (210..=300).step_by(10) {
            bench.step(
                ms(t),
                HpcSupervisorInput {
                    heartbeat: Some(beat(ms(t), 1)),
                    ..HpcSupervisorInput::default()
                },
            );
        }
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), vec![ms(230)]);
    }

    #[test]
    fn the_sequence_wraps_around() {
        let mut bench = Bench::new();
        bench.sequence = u32::MAX - 5;
        assert_eq!(bench.healthy(0, 300).state, HpcState::Available);
        assert!(bench.sequence < 100, "wrapped");
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), []);
    }

    #[test]
    fn the_loss_is_reported_once_per_episode() {
        let mut bench = Bench::available();
        let output = bench.silent(210, 1_000);
        assert_eq!(output.state, HpcState::Lost);
        assert!(!output.availability.autonomous);
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), vec![ms(230)]);
    }

    #[test]
    fn recovers_after_the_qualification_window() {
        let mut bench = Bench::available();
        bench.silent(210, 300);
        let output = bench.healthy(310, 310);
        assert_eq!(output.state, HpcState::Qualifying { since: ms(310) });
        assert!(!output.availability.autonomous);
        assert!(!bench.healthy(320, 400).availability.autonomous);
        let output = bench.healthy(410, 410);
        assert_eq!(output.state, HpcState::Available);
        assert!(output.availability.autonomous);
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost).len(), 1);

        bench.silent(420, 500);
        assert_eq!(
            bench.raised(FaultCode::HpcLivenessLost),
            vec![ms(230), ms(440)],
            "a new episode after the recovery"
        );
    }

    #[test]
    fn a_restarted_hpc_may_restart_its_sequence() {
        let mut bench = Bench::available();
        bench.silent(210, 300);
        bench.sequence = 0;
        assert_eq!(bench.healthy(310, 500).state, HpcState::Available);
    }

    #[test]
    fn a_loss_during_qualification_restarts_the_window_without_a_new_report() {
        let mut bench = Bench::available();
        bench.silent(210, 300);
        bench.healthy(310, 380);
        assert_eq!(bench.silent(390, 420).state, HpcState::Lost);
        let output = bench.healthy(430, 430);
        assert_eq!(output.state, HpcState::Qualifying { since: ms(430) });
        assert_eq!(bench.healthy(440, 530).state, HpcState::Available);
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), vec![ms(230)]);
    }

    #[test]
    fn an_hpc_lost_before_it_was_ever_available_is_not_a_fault() {
        let mut bench = Bench::new();
        bench.healthy(0, 50);
        assert_eq!(bench.silent(60, 300).state, HpcState::Lost);
        assert!(
            bench
                .outputs
                .iter()
                .all(|(_, o)| o.raised.codes().count() == 0)
        );
    }

    /// Heartbeats on every tick from `from` to `to`, and no stream frame.
    fn heartbeats_only(bench: &mut Bench, from: u64, to: u64) -> HpcSupervisorOutput {
        let mut last = None;
        for t in (from..=to).step_by(10) {
            bench.sequence += 1;
            let sequence = bench.sequence;
            last = Some(bench.step(
                ms(t),
                HpcSupervisorInput {
                    heartbeat: Some(beat(ms(t), sequence)),
                    ..HpcSupervisorInput::default()
                },
            ));
        }
        last.expect("at least one step")
    }

    #[test]
    fn stream_gap_at_its_budget_edge() {
        // The last stream frame arrives at 200 ms; its gap budget is 300 ms.
        let mut bench = Bench::available();
        assert_eq!(
            heartbeats_only(&mut bench, 210, 490).state,
            HpcState::Available
        );
        bench.sequence += 1;
        let sequence = bench.sequence;
        let output = bench.step(
            Instant::from_nanos(ms(500).as_nanos() - 1),
            HpcSupervisorInput {
                heartbeat: Some(beat(ms(499), sequence)),
                ..HpcSupervisorInput::default()
            },
        );
        assert_eq!(output.state, HpcState::Available, "1 ns inside the budget");
        let output = heartbeats_only(&mut bench, 500, 500);
        assert_eq!(output.state, HpcState::Invalid, "on the budget");
        assert!(!output.availability.autonomous);
        assert!(output.raised.command_invalid);
        assert!(!output.raised.liveness_lost);
        heartbeats_only(&mut bench, 510, 800);
        assert_eq!(bench.raised(FaultCode::HpcCommandInvalid), vec![ms(500)]);
    }

    #[test]
    fn stream_frames_over_their_latency_budget_do_not_count() {
        let mut bench = Bench::available();
        for t in (210..=600).step_by(10) {
            bench.sequence += 1;
            let sequence = bench.sequence;
            // Every frame after the last good one at 200 ms is 301 ms late.
            let late = (t > 300).then(|| Arrival {
                at: ms(t),
                stamp: Some(ms(t - 301)),
            });
            bench.step(
                ms(t),
                HpcSupervisorInput {
                    heartbeat: Some(beat(ms(t), sequence)),
                    streams: [late],
                },
            );
        }
        assert_eq!(bench.raised(FaultCode::HpcCommandInvalid), vec![ms(500)]);
    }

    #[test]
    fn a_single_late_stream_frame_does_not_flap() {
        let mut bench = Bench::available();
        bench.sequence += 1;
        let sequence = bench.sequence;
        bench.step(
            ms(210),
            HpcSupervisorInput {
                heartbeat: Some(beat(ms(210), sequence)),
                streams: [Some(Arrival {
                    at: ms(210),
                    stamp: Some(ms(0)),
                })],
            },
        );
        assert_eq!(bench.healthy(220, 800).state, HpcState::Available);
        assert!(
            bench
                .outputs
                .iter()
                .all(|(_, o)| o.raised.codes().count() == 0)
        );
    }

    #[test]
    fn a_stream_back_in_contract_qualifies_again() {
        let mut bench = Bench::available();
        heartbeats_only(&mut bench, 210, 550);
        assert_eq!(bench.node.state(), HpcState::Invalid);
        let output = bench.healthy(600, 600);
        assert_eq!(output.state, HpcState::Qualifying { since: ms(600) });
        assert_eq!(bench.healthy(610, 700).state, HpcState::Available);
        assert_eq!(bench.raised(FaultCode::HpcCommandInvalid), vec![ms(500)]);
    }

    #[test]
    fn a_heartbeat_loss_while_invalid_is_reported_too() {
        let mut bench = Bench::available();
        heartbeats_only(&mut bench, 210, 550);
        bench.silent(560, 700);
        assert_eq!(bench.node.state(), HpcState::Lost);
        assert_eq!(bench.raised(FaultCode::HpcCommandInvalid), vec![ms(500)]);
        assert_eq!(bench.raised(FaultCode::HpcLivenessLost), vec![ms(580)]);
    }

    #[test]
    fn a_stream_never_seen_blocks_availability_without_a_fault() {
        let mut bench = Bench::new();
        let output = heartbeats_only(&mut bench, 0, 1_000);
        assert_eq!(output.state, HpcState::Invalid);
        assert!(
            bench
                .outputs
                .iter()
                .all(|(_, o)| !o.availability.autonomous)
        );
        assert!(
            bench
                .outputs
                .iter()
                .all(|(_, o)| o.raised.codes().count() == 0)
        );
    }

    #[test]
    fn without_a_valid_time_base_latency_is_not_checked() {
        let mut node = HpcSupervisor::new(HpcSupervisorConfig {
            qualification_window: Duration::ZERO,
            ..CONFIG
        });
        let unstamped = Arrival {
            at: ms(10),
            stamp: None,
        };
        let input = HpcSupervisorInput {
            heartbeat: Some(HeartbeatSample {
                arrival: unstamped,
                sequence: 1,
            }),
            streams: [Some(unstamped)],
        };
        assert_eq!(node.step(&input, ms(10)).state, HpcState::Available);
    }

    #[test]
    fn a_stamp_after_the_arrival_counts_as_no_latency() {
        let mut node = HpcSupervisor::new(HpcSupervisorConfig {
            qualification_window: Duration::ZERO,
            ..CONFIG
        });
        let early = Arrival {
            at: ms(10),
            stamp: Some(ms(11)),
        };
        let input = HpcSupervisorInput {
            heartbeat: Some(HeartbeatSample {
                arrival: early,
                sequence: 1,
            }),
            streams: [Some(early)],
        };
        assert_eq!(node.step(&input, ms(10)).state, HpcState::Available);
    }

    #[test]
    fn raised_codes_come_in_table_order() {
        let both = super::RaisedFaults {
            liveness_lost: true,
            command_invalid: true,
        };
        let codes: Vec<_> = both.codes().collect();
        assert_eq!(
            codes,
            vec![FaultCode::HpcLivenessLost, FaultCode::HpcCommandInvalid]
        );
    }
}
