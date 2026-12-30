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

//! Island node `N2` `si_hpc_supervisor`: binds `si_nodes::hpc_supervisor` to
//! nano-ros endpoints (README.md).
//!
//! The subscriptions keep the newest heartbeat and capability vector with
//! their arrival times; the 100 Hz tick steps the logic and publishes, on every
//! step, the availability for `I7` and, when it raises one, a fault to `N8`.
//! A silent heartbeat also steps it when the subscription's requested deadline
//! (the heartbeat timeout, in the contract) passes, between two ticks.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

use autoware_safety_island_msgs::msg::{FaultEvent, HpcCapability, HpcHeartbeat};
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::hpc_supervisor::{
    Arrival, Availability, HeartbeatSample, HpcState, HpcSupervisor, HpcSupervisorConfig,
    HpcSupervisorInput, StreamBudget,
};
use tier4_system_msgs::msg::OperationModeAvailability;

static LOGGER: Logger = Logger::new("si_hpc_supervisor");

const HEARTBEAT_TOPIC: &str = "/si/verified/heartbeat";
const CAPABILITY_TOPIC: &str = "/si/verified/capability";
const FAULT_EVENT_TOPIC: &str = "/si/internal/fault_event";
const AVAILABILITY_TOPIC: &str = "/system/operation_mode/availability";

/// The P0 cycle, the rate of the `tick` path in the node's contract.
const TICK_PERIOD_MS: u64 = 10;

/// `FaultEvent.source` of `N2`.
const SOURCE: u16 = 2;

/// The supervised streams besides the heartbeat: the capability vector.
const STREAMS: usize = 1;

/// The parameters, in milliseconds, as `register` read them. `UNSET` until
/// then, or when a parameter is missing or not a number.
const UNSET: u32 = u32::MAX;
static HEARTBEAT_TIMEOUT_MS: AtomicU32 = AtomicU32::new(UNSET);
static HEARTBEAT_MAX_LATENCY_MS: AtomicU32 = AtomicU32::new(UNSET);
static CAPABILITY_MAX_GAP_MS: AtomicU32 = AtomicU32::new(UNSET);
static CAPABILITY_MAX_LATENCY_MS: AtomicU32 = AtomicU32::new(UNSET);
static QUALIFICATION_WINDOW_MS: AtomicU32 = AtomicU32::new(UNSET);

fn read_param(ctx: &NodeContext<'_>, name: &str, slot: &AtomicU32) -> bool {
    match ctx.param(name).and_then(|v| v.parse::<u32>().ok()) {
        Some(value) if value != UNSET => {
            slot.store(value, Ordering::Relaxed);
            true
        }
        _ => {
            log_error!(&LOGGER, "parameter {} missing or invalid", name);
            false
        }
    }
}

fn millis(slot: &AtomicU32) -> Option<Duration> {
    match slot.load(Ordering::Relaxed) {
        UNSET => None,
        ms => Some(Duration::from_millis(u64::from(ms))),
    }
}

/// The configuration from the parameters. Without all of them the node never
/// offers `autonomous`: the qualification window never ends.
fn config() -> HpcSupervisorConfig<STREAMS> {
    let fallback = Duration::MAX;
    let window = [
        &HEARTBEAT_TIMEOUT_MS,
        &HEARTBEAT_MAX_LATENCY_MS,
        &CAPABILITY_MAX_GAP_MS,
        &CAPABILITY_MAX_LATENCY_MS,
    ]
    .iter()
    .all(|slot| millis(slot).is_some())
    .then(|| millis(&QUALIFICATION_WINDOW_MS))
    .flatten()
    .unwrap_or(fallback);
    HpcSupervisorConfig {
        heartbeat_timeout: millis(&HEARTBEAT_TIMEOUT_MS).unwrap_or(Duration::ZERO),
        heartbeat_max_latency: millis(&HEARTBEAT_MAX_LATENCY_MS).unwrap_or(Duration::ZERO),
        qualification_window: window,
        streams: [StreamBudget {
            max_gap: millis(&CAPABILITY_MAX_GAP_MS).unwrap_or(Duration::ZERO),
            max_latency: millis(&CAPABILITY_MAX_LATENCY_MS).unwrap_or(Duration::ZERO),
        }],
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

/// The arrival of a frame now. Its stamp is not on the island's time base
/// until `N12` provides one (#24), so its latency is not checked yet.
fn arrival_now() -> Arrival {
    Arrival {
        at: now(),
        stamp: None,
    }
}

/// The message of the step function's availability. The stamp is ROS time, as
/// Autoware stamps it: nano-ros times a subscription's `max_latency` against
/// that clock.
fn availability_msg(availability: &Availability, stamp: nros::Time) -> OperationModeAvailability {
    let mut msg = OperationModeAvailability {
        stop: availability.stop,
        autonomous: availability.autonomous,
        local: availability.local,
        remote: availability.remote,
        emergency_stop: availability.emergency_stop,
        comfortable_stop: availability.comfortable_stop,
        pull_over: availability.pull_over,
        ..OperationModeAvailability::default()
    };
    msg.stamp.sec = stamp.sec;
    msg.stamp.nanosec = stamp.nanosec;
    msg
}

/// The component's state: the logic and the input of its next step.
pub struct State {
    supervisor: Option<HpcSupervisor<STREAMS>>,
    input: HpcSupervisorInput<STREAMS>,
}

impl State {
    fn tick(&mut self, ctx: &mut CallbackCtx<'_>) {
        let supervisor = self
            .supervisor
            .get_or_insert_with(|| HpcSupervisor::new(config()));
        let before = supervisor.state();
        let at = now();
        let output = supervisor.step(&self.input, at);
        self.input = HpcSupervisorInput::default();
        if core::mem::discriminant(&before) != core::mem::discriminant(&output.state) {
            log_info!(&LOGGER, "HPC {}", state_name(output.state));
        }
        // One stamp for the step's availability and the faults it raises: they
        // are one decision.
        let stamp = nros::Clock::ros_time().now();
        if ctx
            .publish_to_topic::<OperationModeAvailability, 64>(
                AVAILABILITY_TOPIC,
                &availability_msg(&output.availability, stamp),
            )
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the availability");
        }
        for code in output.raised.codes() {
            let mut event = FaultEvent {
                source: SOURCE,
                code: code.as_u32(),
                severity: FaultEvent::SEVERITY_HPC_LOST,
                ..FaultEvent::default()
            };
            event.stamp.sec = stamp.sec;
            event.stamp.nanosec = stamp.nanosec;
            if ctx
                .publish_to_topic::<FaultEvent, 64>(FAULT_EVENT_TOPIC, &event)
                .is_err()
            {
                log_warn!(&LOGGER, "could not publish {}", code.name());
            }
        }
    }
}

const fn state_name(state: HpcState) -> &'static str {
    match state {
        HpcState::Unknown => "unknown",
        HpcState::Qualifying { .. } => "qualifying",
        HpcState::Available => "available",
        HpcState::Invalid => "invalid",
        HpcState::Lost => "lost",
    }
}

/// The nano-ros component.
pub struct HpcSupervisorNode;

impl Component for HpcSupervisorNode {
    const NAME: &'static str = "si_hpc_supervisor";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(2, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let configured = [
            read_param(ctx, "heartbeat_timeout_ms", &HEARTBEAT_TIMEOUT_MS),
            read_param(ctx, "heartbeat_max_latency_ms", &HEARTBEAT_MAX_LATENCY_MS),
            read_param(ctx, "capability_max_gap_ms", &CAPABILITY_MAX_GAP_MS),
            read_param(ctx, "capability_max_latency_ms", &CAPABILITY_MAX_LATENCY_MS),
            read_param(ctx, "qualification_window_ms", &QUALIFICATION_WINDOW_MS),
        ]
        .iter()
        .all(|ok| *ok);
        let mut node = ctx.create_node(NodeOptions::new("si_hpc_supervisor"))?;
        node.callback_group("main")?;
        let _heartbeat = node
            .create_subscription_for_callback_name::<HpcHeartbeat>("heartbeat", HEARTBEAT_TOPIC)?;
        let _capability = node.create_subscription_for_callback_name::<HpcCapability>(
            "capability",
            CAPABILITY_TOPIC,
        )?;
        let fault_event = node.create_publisher_for_topic::<FaultEvent>(FAULT_EVENT_TOPIC)?;
        let availability =
            node.create_publisher_for_topic::<OperationModeAvailability>(AVAILABILITY_TOPIC)?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        node.callback_for_name("tick")
            .publishes_entity(&availability)?
            .publishes_entity(&fault_event)?;
        // The contract's reaction to a silent heartbeat: the image runs it when
        // the heartbeat's requested deadline passes (mechanism `qos`).
        node.callback_for_name("declare_hpc_lost")
            .publishes_entity(&availability)?
            .publishes_entity(&fault_event)?;
        if configured {
            log_info!(
                &LOGGER,
                "Supervising the HPC: heartbeat timeout {} ms",
                HEARTBEAT_TIMEOUT_MS.load(Ordering::Relaxed)
            );
        } else {
            log_error!(
                &LOGGER,
                "Not configured: the HPC is never offered as available"
            );
        }
        Ok(())
    }
}

impl ExecutableNode for HpcSupervisorNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            supervisor: None,
            input: HpcSupervisorInput::default(),
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "heartbeat" => {
                if let Ok(msg) = ctx.message::<HpcHeartbeat>() {
                    state.input.heartbeat = Some(HeartbeatSample {
                        arrival: arrival_now(),
                        sequence: msg.sequence,
                    });
                }
            }
            "capability" => {
                if ctx.message::<HpcCapability>().is_ok() {
                    state.input.streams[0] = Some(arrival_now());
                }
            }
            "tick" | "declare_hpc_lost" => state.tick(ctx),
            _ => {}
        }
    }
}

nros::node!(HpcSupervisorNode);
