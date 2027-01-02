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

//! Island node `N1` `si_safety_gateway`: binds `si_nodes::safety_gateway` to
//! nano-ros (README.md).
//!
//! `register` installs the image's E2E fault sink ([`sink`]) before it
//! creates anything. nano-ros calls the sink on the receive path of every
//! companion subscription of the image, for every frame that is not valid;
//! the sink copies the verdict into [`VERDICTS`], or counts it in
//! [`DROPPED`] when the queue is full. The `drain` timer empties the queue
//! into the step function and publishes what it raises. Each `N12` status the
//! drain reads also sets the image's time base for every E2E age check
//! (`nros::set_time_base_valid`): while it is invalid, a frame under an age
//! limit is late, reported and never passed.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};

use autoware_safety_island_msgs::msg::{FaultEvent, TimeBaseStatus};
use heapless::mpmc::MpMcQueue;
use nros::companion::{CompanionFault, FrameFault, Verdict};
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{Port, REACTION_TABLE, Severity};
use si_nodes::safety_gateway::{
    E2eVerdict, GatewayInput, Judgement, MAX_VERDICTS, Refusal, SafetyGateway, TimeBaseReport,
    VerdictKind, Verdicts,
};

static LOGGER: Logger = Logger::new("si_safety_gateway");

const FAULT_EVENT_TOPIC: &str = "/si/internal/fault_event";
const TIME_BASE_TOPIC: &str = "/si/internal/time_base";

/// The rate of the `drain` path in the node's contract: the P0 period.
const DRAIN_PERIOD_MS: u64 = 10;

/// `FaultEvent.source` of `N1`.
const SOURCE: u16 = 1;

/// The verdicts the sink copied and the drain has not taken yet. Bounded:
/// the sink drops the newest when it is full.
static VERDICTS: MpMcQueue<E2eVerdict, MAX_VERDICTS> = MpMcQueue::new();

/// Verdicts the sink had no room for since boot, wrapping.
static DROPPED: AtomicU32 = AtomicU32::new(0);

/// The image's E2E fault sink: one bounded copy of the verdict, no heap, no
/// lock, no I/O. Runs on the receive path inside a subscription's take, on
/// whichever executor took the frame.
fn sink(fault: &CompanionFault<'_>) {
    if VERDICTS.enqueue(copy(fault)).is_err() {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

fn copy(fault: &CompanionFault<'_>) -> E2eVerdict {
    let kind = match fault.verdict {
        Verdict::Refused(FrameFault::ShortHeader { .. }) => {
            VerdictKind::Refused(Refusal::ShortHeader)
        }
        Verdict::Refused(FrameFault::LengthMismatch { .. }) => {
            VerdictKind::Refused(Refusal::LengthMismatch)
        }
        Verdict::Refused(FrameFault::CrcMismatch) => VerdictKind::Refused(Refusal::CrcMismatch),
        Verdict::Refused(FrameFault::WrongDataId { carried, .. }) => {
            VerdictKind::Refused(Refusal::WrongDataId { carried })
        }
        Verdict::Judged(judged) => VerdictKind::Judged(Judgement {
            lost: u32::try_from(judged.lost).unwrap_or(u32::MAX),
            repeated: judged.repeated,
            late: judged.late,
            age_ms: judged.age_ms,
            publisher_changed: judged.publisher_changed,
            withheld: judged.withheld,
        }),
    };
    E2eVerdict {
        data_id: fault.data_id,
        kind,
        refused: fault.refused,
        reported: fault.reported,
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

/// The severity `N8`'s reaction table gives `code` from `N1`; `N8` reads
/// the table, not this field.
fn severity(code: FaultCode) -> Severity {
    REACTION_TABLE
        .iter()
        .find(|row| row.code == code && row.port == Port::N1)
        .map_or(Severity::None, |row| row.reaction.severity())
}

fn publish_fault(ctx: &CallbackCtx<'_>, code: FaultCode) {
    let mut event = FaultEvent {
        source: SOURCE,
        code: code.as_u32(),
        severity: severity(code).as_u8(),
        ..FaultEvent::default()
    };
    let stamp = nros::Clock::ros_time().now();
    event.stamp.sec = stamp.sec;
    event.stamp.nanosec = stamp.nanosec;
    if ctx
        .publish_to_topic::<FaultEvent, 64>(FAULT_EVENT_TOPIC, &event)
        .is_err()
    {
        log_warn!(&LOGGER, "could not publish {}", code.name());
    }
}

fn log_verdict(verdict: &E2eVerdict) {
    let id = verdict.data_id;
    match verdict.kind {
        VerdictKind::Refused(Refusal::WrongDataId { carried }) => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL data id {}: refused, carries data id {}",
            id,
            carried
        ),
        VerdictKind::Refused(Refusal::ShortHeader) => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL data id {}: refused, short header",
            id
        ),
        VerdictKind::Refused(Refusal::LengthMismatch) => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL data id {}: refused, length mismatch",
            id
        ),
        VerdictKind::Refused(Refusal::CrcMismatch) => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL data id {}: refused, CRC mismatch",
            id
        ),
        VerdictKind::Judged(j) => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL data id {}: lost {} repeated {} late {} new publisher {} withheld {}",
            id,
            j.lost,
            j.repeated,
            j.late,
            j.publisher_changed,
            j.withheld
        ),
    }
}

/// The component's state: the logic and the status read since the previous
/// drain.
pub struct State {
    gateway: SafetyGateway,
    time_base: Option<TimeBaseReport>,
}

impl State {
    fn drain(&mut self, ctx: &CallbackCtx<'_>) {
        let mut verdicts = Verdicts::new();
        while !verdicts.is_full() {
            let Some(verdict) = VERDICTS.dequeue() else {
                break;
            };
            let _ = verdicts.push(verdict);
        }
        let input = GatewayInput {
            time_base: self.time_base.take(),
            verdicts,
            dropped: DROPPED.load(Ordering::Relaxed),
        };
        let trusted = self.gateway.ages_trusted();
        let output = self.gateway.step(&input, now());
        if input.time_base.is_some() {
            nros::set_time_base_valid(self.gateway.ages_trusted());
        }
        if trusted != self.gateway.ages_trusted() {
            log_info!(
                &LOGGER,
                "time base {}",
                if self.gateway.ages_trusted() {
                    "valid: ages trusted"
                } else {
                    "invalid: ages not trusted"
                }
            );
        }
        for verdict in input.verdicts.as_slice() {
            log_verdict(verdict);
        }
        if output.dropped > 0 {
            log_warn!(
                &LOGGER,
                "E2E_VERIFY_FAIL: {} verdicts dropped, the queue was full",
                output.dropped
            );
        }
        for code in output.faults() {
            publish_fault(ctx, code);
        }
    }
}

/// The nano-ros component.
pub struct SafetyGatewayNode;

impl Component for SafetyGatewayNode {
    const NAME: &'static str = "si_safety_gateway";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(1, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        if let Err(claimed) = nros::companion::set_fault_hook(Some(sink)) {
            log_error!(&LOGGER, "E2E fault sink not installed: {}", claimed);
            return Err(nros::NodeDeclError::Runtime);
        }
        let mut node = ctx.create_node(NodeOptions::new("si_safety_gateway"))?;
        let _time_base = node.create_subscription_for_callback_name::<TimeBaseStatus>(
            "time_base",
            TIME_BASE_TOPIC,
        )?;
        let fault_event = node.create_publisher_for_topic::<FaultEvent>(FAULT_EVENT_TOPIC)?;
        let _drain = node
            .create_timer_for_callback_name("drain", TimerDuration::from_millis(DRAIN_PERIOD_MS))?;
        node.callback_for_name("drain")
            .publishes_entity(&fault_event)?;
        log_info!(
            &LOGGER,
            "Safety gateway up: E2E fault sink installed, up to {} verdicts a drain every {} ms",
            MAX_VERDICTS,
            DRAIN_PERIOD_MS
        );
        Ok(())
    }
}

impl ExecutableNode for SafetyGatewayNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            gateway: SafetyGateway::new(),
            time_base: None,
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "time_base" => {
                // A status that does not decode does not vouch for the time base.
                state.time_base = Some(ctx.message::<TimeBaseStatus>().map_or(
                    TimeBaseReport {
                        valid: false,
                        fault_code: 0,
                    },
                    |msg| TimeBaseReport {
                        valid: msg.valid,
                        fault_code: msg.fault_code,
                    },
                ));
            }
            "drain" => state.drain(ctx),
            _ => {}
        }
    }
}

nros::node!(SafetyGatewayNode);
