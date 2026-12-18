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

//! Island node `N8` `si_fault_manager`: binds `si_nodes::fault_manager` to
//! nano-ros endpoints (README.md).
//!
//! A fault report steps the logic at once and publishes the verdict (the
//! contract's `verdict` path); the 100 Hz tick publishes it again (`tick`).
//! Sensor validity is kept for the next step.

#![no_std]

use autoware_safety_island_msgs::msg::{FaultEvent, FaultVerdict, SensorValidity};
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_info, log_warn};
use si_core::{DtcTable, Sensor};
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{
    FaultManager, FaultManagerInput, FaultReport, MAX_REPORTS, Refusal, Verdict,
};

static LOGGER: Logger = Logger::new("si_fault_manager");

const FAULT_EVENT_TOPIC: &str = "/si/internal/fault_event";
const SENSOR_VALIDITY_TOPIC: &str = "/si/internal/sensor_validity";
const FAULT_VERDICT_TOPIC: &str = "/si/internal/fault_verdict";

/// The P0 cycle, the rate of the `tick` path in the node's contract.
const TICK_PERIOD_MS: u64 = 10;

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

/// The component's state: the logic and the input of its next step.
pub struct State {
    manager: FaultManager,
    input: FaultManagerInput,
    queued: usize,
}

impl State {
    fn queue(&mut self, report: FaultReport) {
        if let Some(slot) = self.input.reports.get_mut(self.queued) {
            *slot = Some(report);
            self.queued += 1;
        } else {
            log_warn!(
                &LOGGER,
                "more than {} reports in one step; code {} from {} dropped",
                MAX_REPORTS,
                report.code,
                report.source
            );
        }
    }

    fn step(&mut self, ctx: &mut CallbackCtx<'_>) {
        let at = now();
        let output = self.manager.step(&self.input, at);
        self.input = FaultManagerInput::default();
        self.queued = 0;
        for (report, why) in output.refused.iter().flatten() {
            log_warn!(
                &LOGGER,
                "refused code {} from source {}: {}",
                report.code,
                report.source,
                refusal_name(*why)
            );
        }
        for dtc in output.dtc_updates.iter().flatten() {
            log_info!(
                &LOGGER,
                "DTC {} from source {}, drive cycles {}",
                dtc.code.name(),
                dtc.source,
                dtc.occurrences
            );
        }
        if output.changed {
            log_info!(
                &LOGGER,
                "verdict severity {} code {}",
                output.verdict.severity.as_u8(),
                output.verdict.code.name()
            );
        }
        publish(ctx, output.verdict, at);
    }
}

fn publish(ctx: &mut CallbackCtx<'_>, verdict: Verdict, at: Instant) {
    let mut msg = FaultVerdict {
        severity: verdict.severity.as_u8(),
        fault_code: verdict.code.as_u32(),
        ..FaultVerdict::default()
    };
    let nanos = at.as_nanos();
    msg.stamp.sec = i32::try_from(nanos / 1_000_000_000).unwrap_or(i32::MAX);
    msg.stamp.nanosec = u32::try_from(nanos % 1_000_000_000).unwrap_or(0);
    if ctx
        .publish_to_topic::<FaultVerdict, 64>(FAULT_VERDICT_TOPIC, &msg)
        .is_err()
    {
        log_warn!(&LOGGER, "could not publish the verdict");
    }
}

const fn refusal_name(why: Refusal) -> &'static str {
    match why {
        Refusal::UnknownSource => "unknown source",
        Refusal::Unconnected => "port has no producer yet",
        Refusal::NotInTree => "code not in the port's fault tree",
    }
}

/// The nano-ros component.
pub struct FaultManagerNode;

impl Component for FaultManagerNode {
    const NAME: &'static str = "si_fault_manager";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(1, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let mut node = ctx.create_node(NodeOptions::new("si_fault_manager"))?;
        node.callback_group("main")?;
        let _fault_event = node.create_subscription_for_callback_name::<FaultEvent>(
            "fault_event",
            FAULT_EVENT_TOPIC,
        )?;
        let _sensor_validity = node.create_subscription_for_callback_name::<SensorValidity>(
            "sensor_validity",
            SENSOR_VALIDITY_TOPIC,
        )?;
        let fault_verdict = node.create_publisher_for_topic::<FaultVerdict>(FAULT_VERDICT_TOPIC)?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        node.callback_for_name("fault_event")
            .publishes_entity(&fault_verdict)?;
        node.callback_for_name("tick")
            .publishes_entity(&fault_verdict)?;
        log_info!(
            &LOGGER,
            "Fault manager up: {} source ports, {} reaction rows",
            si_nodes::fault_manager::PORTS.len(),
            si_nodes::fault_manager::REACTION_TABLE.len()
        );
        Ok(())
    }
}

impl ExecutableNode for FaultManagerNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            manager: FaultManager::new(DtcTable::new()),
            input: FaultManagerInput::default(),
            queued: 0,
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "fault_event" => {
                if let Ok(msg) = ctx.message::<FaultEvent>() {
                    state.queue(FaultReport {
                        source: msg.source,
                        code: msg.code,
                    });
                    state.step(ctx);
                }
            }
            "sensor_validity" => {
                let Ok(msg) = ctx.message::<SensorValidity>() else {
                    return;
                };
                if let Some(sensor) = Sensor::from_u8(msg.sensor) {
                    state.input.sensor_validity[sensor as usize] = Some(msg.valid);
                }
            }
            "tick" => state.step(ctx),
            _ => {}
        }
    }
}

nros::node!(FaultManagerNode);
