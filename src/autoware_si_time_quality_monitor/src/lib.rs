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

//! Island node `N12` `si_time_quality_monitor`: binds
//! `si_nodes::time_quality_monitor` to nano-ros endpoints (README.md).
//!
//! The subscription folds every gPTP sync report since the previous step;
//! the 1 Hz tick steps the logic and publishes the time-base status for `N1`.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

use autoware_safety_island_msgs::msg::{GptpSyncState, TimeBaseStatus};
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::time_quality_monitor::{
    Invalidity, SyncReport, SyncReports, TimeBase, TimeQualityConfig, TimeQualityInput,
    TimeQualityMonitor,
};

static LOGGER: Logger = Logger::new("si_time_quality_monitor");

const SYNC_STATE_TOPIC: &str = "/si/platform/gptp_sync_state";
const TIME_BASE_TOPIC: &str = "/si/internal/time_base";

/// The rate of the `tick` path in the node's contract.
const TICK_PERIOD_MS: u64 = 1_000;

/// The parameters as `register` read them. `UNSET` until then, or when a
/// parameter is missing or not a number.
const UNSET: u32 = u32::MAX;
static MAX_OFFSET_NS: AtomicU32 = AtomicU32::new(UNSET);
static SYNC_TIMEOUT_MS: AtomicU32 = AtomicU32::new(UNSET);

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

/// The configuration from the parameters. Without all of them the sync
/// timeout is zero, so the time base is never valid.
fn config() -> TimeQualityConfig {
    match (
        MAX_OFFSET_NS.load(Ordering::Relaxed),
        SYNC_TIMEOUT_MS.load(Ordering::Relaxed),
    ) {
        (UNSET, _) | (_, UNSET) => TimeQualityConfig {
            max_offset: Duration::ZERO,
            sync_timeout: Duration::ZERO,
        },
        (offset, timeout) => TimeQualityConfig {
            max_offset: Duration::from_nanos(u64::from(offset)),
            sync_timeout: Duration::from_millis(u64::from(timeout)),
        },
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

const fn reason(time_base: TimeBase) -> u8 {
    match time_base {
        TimeBase::Valid => TimeBaseStatus::REASON_NONE,
        TimeBase::Invalid(Invalidity::NoReport) => TimeBaseStatus::REASON_NO_REPORT,
        TimeBase::Invalid(Invalidity::NotSynchronized) => TimeBaseStatus::REASON_NOT_SYNCHRONIZED,
        TimeBase::Invalid(Invalidity::OffsetOutOfBound) => {
            TimeBaseStatus::REASON_OFFSET_OUT_OF_BOUND
        }
    }
}

const fn reason_name(time_base: TimeBase) -> &'static str {
    match time_base {
        TimeBase::Valid => "valid",
        TimeBase::Invalid(Invalidity::NoReport) => "invalid: no sync report",
        TimeBase::Invalid(Invalidity::NotSynchronized) => "invalid: not synchronised",
        TimeBase::Invalid(Invalidity::OffsetOutOfBound) => "invalid: offset beyond the bound",
    }
}

/// The component's state: the logic and the input of its next step.
pub struct State {
    monitor: Option<TimeQualityMonitor>,
    input: TimeQualityInput,
}

impl State {
    fn tick(&mut self, ctx: &mut CallbackCtx<'_>) {
        let monitor = self
            .monitor
            .get_or_insert_with(|| TimeQualityMonitor::new(config()));
        let before = monitor.time_base();
        let output = monitor.step(&self.input, now());
        self.input = TimeQualityInput::default();
        if before != output.time_base {
            log_info!(&LOGGER, "time base {}", reason_name(output.time_base));
        }
        if let Some(code) = output.raised {
            log_warn!(&LOGGER, "{}", code.name());
        }
        let mut msg = TimeBaseStatus {
            valid: output.time_base.is_valid(),
            reason: reason(output.time_base),
            fault_code: output.fault.map_or(0, |code| code.as_u32()),
            ..TimeBaseStatus::default()
        };
        // ROS time: nano-ros times a subscription's max_latency against it.
        let stamp = nros::Clock::ros_time().now();
        msg.stamp.sec = stamp.sec;
        msg.stamp.nanosec = stamp.nanosec;
        if ctx
            .publish_to_topic::<TimeBaseStatus, 64>(TIME_BASE_TOPIC, &msg)
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the time-base status");
        }
    }
}

/// The nano-ros component.
pub struct TimeQualityMonitorNode;

impl Component for TimeQualityMonitorNode {
    const NAME: &'static str = "si_time_quality_monitor";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(1, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let configured = [
            read_param(ctx, "max_offset_ns", &MAX_OFFSET_NS),
            read_param(ctx, "sync_timeout_ms", &SYNC_TIMEOUT_MS),
        ]
        .iter()
        .all(|ok| *ok);
        let mut node = ctx.create_node(NodeOptions::new("si_time_quality_monitor"))?;
        let _sync_state = node.create_subscription_for_callback_name::<GptpSyncState>(
            "sync_state",
            SYNC_STATE_TOPIC,
        )?;
        let time_base = node.create_publisher_for_topic::<TimeBaseStatus>(TIME_BASE_TOPIC)?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        node.callback_for_name("tick")
            .publishes_entity(&time_base)?;
        if configured {
            log_info!(
                &LOGGER,
                "Time quality monitor up: offset bound {} ns, sync timeout {} ms",
                MAX_OFFSET_NS.load(Ordering::Relaxed),
                SYNC_TIMEOUT_MS.load(Ordering::Relaxed)
            );
        } else {
            log_error!(
                &LOGGER,
                "Not configured: the time base is never declared valid"
            );
        }
        Ok(())
    }
}

impl ExecutableNode for TimeQualityMonitorNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            monitor: None,
            input: TimeQualityInput::default(),
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "sync_state" => {
                if let Ok(msg) = ctx.message::<GptpSyncState>() {
                    let report = SyncReport {
                        synchronized: msg.synchronized,
                        offset_ns: msg.offset_ns,
                    };
                    state.input.reports =
                        Some(SyncReports::with(state.input.reports, now(), report));
                }
            }
            "tick" => state.tick(ctx),
            _ => {}
        }
    }
}

nros::node!(TimeQualityMonitorNode);
