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

//! Island node `N3` `si_state_machine`: binds `si_nodes::state_machine` to
//! nano-ros endpoints (README.md).
//!
//! A fault verdict steps the machine at once and publishes the mode and the
//! route state (the contract's `transition` path); the 100 Hz tick steps and
//! publishes them again (`tick`), and the 50 Hz timer publishes `IslandState`
//! (`report`). On each entry into `SAFE_STOP` the step asks `I2` for the stop
//! mode through its `change_operation_mode` service; the call never blocks
//! the node, and its reply, refusal or timeout arrives in `stop_reply`.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

use autoware_planning_msgs::msg::RouteState as RouteStateMsg;
use autoware_safety_island_msgs::msg::{FaultVerdict, IslandMode, IslandState, OddStatus};
use autoware_system_msgs::srv::{
    ChangeOperationMode, ChangeOperationModeRequest, ChangeOperationModeResponse,
};
use autoware_vehicle_msgs::msg::VelocityReport;
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeDeclError,
    NodeOptions, NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{Severity, Verdict};
use si_nodes::state_machine::{
    IslandStatus, RouteState, StateMachine, StateMachineConfig, StateMachineInput,
    StateMachineOutput, StopReply,
};

static LOGGER: Logger = Logger::new("si_state_machine");

const FAULT_VERDICT_TOPIC: &str = "/si/internal/fault_verdict";
const ODD_STATUS_TOPIC: &str = "/si/verified/odd_status";
const ISLAND_MODE_TOPIC: &str = "/si/internal/island_mode";
const ISLAND_STATE_TOPIC: &str = "/si/internal/island_state";
const VELOCITY_STATUS_TOPIC: &str = "/vehicle/status/velocity_status";
const ROUTE_STATE_TOPIC: &str = "/planning/route_state";
/// `I2`'s operation mode request (Autoware's `change_operation_mode`).
const CHANGE_OPERATION_MODE_SERVICE: &str = "/system/operation_mode/change_operation_mode";

/// Below this speed the vehicle is at standstill [m/s], and a standstill
/// report older than the timeout is none: Autoware's stop check, the one
/// `I5` parks on (`stop_mode_operator.cpp`, `vehicle_stop_timeout_`).
const STANDSTILL_SPEED: f32 = 1e-3;
const STANDSTILL_TIMEOUT_NS: u64 = 1_000_000_000;

/// The P0 cycle, the rate of the `tick` path in the node's contract.
const TICK_PERIOD_MS: u64 = 10;
/// The `report` path's period: `IslandState` at 50 Hz (design V1.0 section
/// 8.2).
const REPORT_PERIOD_MS: u64 = 20;

/// `hold_budget_ms` as `register` read it; `UNSET` until then or when it is
/// missing.
const UNSET: u32 = u32::MAX;
static HOLD_BUDGET_MS: AtomicU32 = AtomicU32::new(UNSET);

/// The WP3 configuration with the parameter's hold budget. Without the
/// parameter the budget is zero: B2 would end at once, which is the safe
/// side, and B2's guard is closed in WP3 anyway.
fn config() -> StateMachineConfig {
    let hold_budget = match HOLD_BUDGET_MS.load(Ordering::Relaxed) {
        UNSET => Duration::ZERO,
        ms => Duration::from_millis(u64::from(ms)),
    };
    StateMachineConfig {
        hold_budget,
        ..StateMachineConfig::WP3
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

fn severity(value: u8) -> Severity {
    match value {
        0 => Severity::None,
        1 => Severity::Degrade,
        2 => Severity::HpcLost,
        // An unknown severity is taken as the worst.
        _ => Severity::Blackout,
    }
}

/// The verdict a message carries. An unknown code keeps its severity and is
/// reported as no code.
fn verdict(msg: &FaultVerdict) -> Verdict {
    Verdict {
        severity: severity(msg.severity),
        code: FaultCode::from_u32(msg.fault_code).unwrap_or(FaultCode::None),
    }
}

/// The component's state: the machine, the input of its next step and the
/// last status for the report.
pub struct State {
    machine: Option<StateMachine>,
    input: StateMachineInput,
    status: Option<IslandStatus>,
    /// When the last velocity report said standstill.
    standstill_at: Option<Instant>,
    /// The step asked for a request while the previous one was still in
    /// flight: send it when that one's reply or timeout arrives.
    resend: bool,
}

impl State {
    fn step(&mut self, ctx: &mut CallbackCtx<'_>) {
        let machine = self
            .machine
            .get_or_insert_with(|| StateMachine::new(config()));
        let at = now();
        self.input.standstill = self.standstill_at.is_some_and(|reported| {
            at.checked_nanos_since(reported)
                .is_some_and(|age| age <= STANDSTILL_TIMEOUT_NS)
        });
        let output = machine.step(&self.input, at);
        self.input.verdict = None;
        self.input.road_class = None;
        self.input.stop_reply = None;
        log_transition(&output);
        if output.request_stop {
            self.send_stop_request(ctx);
        }
        self.status = Some(output.status);
        // One ROS-time stamp for the cycle: the mode and the route state of a
        // step carry the same one.
        let cycle = ros_stamp();
        let mut msg = IslandMode {
            mode: output.mode.as_u8(),
            ..IslandMode::default()
        };
        (msg.stamp.sec, msg.stamp.nanosec) = cycle;
        if ctx
            .publish_to_topic::<IslandMode, 64>(ISLAND_MODE_TOPIC, &msg)
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the island mode");
        }
        let mut route = RouteStateMsg {
            state: match output.route_state {
                RouteState::Unknown => RouteStateMsg::UNKNOWN,
                RouteState::Unset => RouteStateMsg::UNSET,
            },
            ..RouteStateMsg::default()
        };
        (route.stamp.sec, route.stamp.nanosec) = cycle;
        if ctx
            .publish_to_topic::<RouteStateMsg, 64>(ROUTE_STATE_TOPIC, &route)
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the route state");
        }
    }

    fn send_stop_request(&mut self, ctx: &mut CallbackCtx<'_>) {
        let request = ChangeOperationModeRequest {
            mode: ChangeOperationModeRequest::STOP,
        };
        match ctx.send_request_for_name::<ChangeOperationModeRequest, 64>(
            CHANGE_OPERATION_MODE_SERVICE,
            &request,
        ) {
            Ok(()) => log_info!(&LOGGER, "stop mode requested"),
            // The previous request's own timeout has not run yet.
            Err(NodeDeclError::Busy) => self.resend = true,
            Err(_) => log_warn!(&LOGGER, "could not send the stop request"),
        }
    }

    /// A reply to the stop request, its refusal, or no reply (timeout or a
    /// failed send).
    fn stop_reply(&mut self, ctx: &mut CallbackCtx<'_>) {
        if self.resend {
            self.resend = false;
            self.send_stop_request(ctx);
            return;
        }
        let reply = if ctx.reply_timed_out() || ctx.send_failed() {
            StopReply::Unanswered
        } else {
            match ctx.message::<ChangeOperationModeResponse>() {
                Ok(r) if r.status.success => StopReply::Accepted,
                Ok(_) => StopReply::Refused,
                Err(_) => StopReply::Unanswered,
            }
        };
        if reply != StopReply::Accepted {
            log_warn!(&LOGGER, "stop request {:?}", reply);
        }
        self.input.stop_reply = Some(reply);
    }

    fn report(&self, ctx: &mut CallbackCtx<'_>) {
        let Some(status) = self.status else {
            return;
        };
        let mut msg = IslandState {
            mode: status.mode.as_u8(),
            fault_code: status.fault_code.as_u32(),
            authority: if status.island_authority {
                IslandState::AUTHORITY_ISLAND
            } else {
                IslandState::AUTHORITY_HPC
            },
            corridor_source: IslandState::CORRIDOR_NONE,
            blackout: status.blackout,
            hold_budget_remaining: status.hold_budget_remaining.as_secs_f32(),
            latched_road_class: status.latched_road_class,
            ..IslandState::default()
        };
        (msg.stamp.sec, msg.stamp.nanosec) = ros_stamp();
        if ctx
            .publish_to_topic::<IslandState, 128>(ISLAND_STATE_TOPIC, &msg)
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the island state");
        }
    }
}

fn log_transition(output: &StateMachineOutput) {
    if let Some(taken) = output.taken {
        log_info!(
            &LOGGER,
            "{} -> {} (fault {})",
            taken.from.name(),
            output.mode.name(),
            output.status.fault_code.name()
        );
    }
}

/// ROS time, as the ported C++ nodes compare it (`nros::time` is monotonic
/// since boot, for the machine's own timing only).
fn ros_stamp() -> (i32, u32) {
    let stamp = nros::Clock::ros_time().now();
    (stamp.sec, stamp.nanosec)
}

/// The nano-ros component.
pub struct StateMachineNode;

impl Component for StateMachineNode {
    const NAME: &'static str = "si_state_machine";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(3, 0, 1, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        match ctx
            .param("hold_budget_ms")
            .and_then(|v| v.parse::<u32>().ok())
        {
            Some(ms) if ms != UNSET => HOLD_BUDGET_MS.store(ms, Ordering::Relaxed),
            _ => log_error!(&LOGGER, "parameter hold_budget_ms missing or invalid"),
        }
        let mut node = ctx.create_node(NodeOptions::new("si_state_machine"))?;
        node.callback_group("main")?;
        let _verdict = node.create_subscription_for_callback_name::<FaultVerdict>(
            "fault_verdict",
            FAULT_VERDICT_TOPIC,
        )?;
        let _odd_status = node
            .create_subscription_for_callback_name::<OddStatus>("odd_status", ODD_STATUS_TOPIC)?;
        let _velocity = node.create_subscription_for_callback_name::<VelocityReport>(
            "velocity",
            VELOCITY_STATUS_TOPIC,
        )?;
        let island_mode = node.create_publisher_for_topic::<IslandMode>(ISLAND_MODE_TOPIC)?;
        let island_state = node.create_publisher_for_topic::<IslandState>(ISLAND_STATE_TOPIC)?;
        let route_state = node.create_publisher_for_topic::<RouteStateMsg>(ROUTE_STATE_TOPIC)?;
        let _change_operation_mode = node
            .create_service_client_with_callback_for_name::<ChangeOperationMode>(
                CHANGE_OPERATION_MODE_SERVICE,
                "stop_reply",
            )?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        let _report = node.create_timer_for_callback_name(
            "report",
            TimerDuration::from_millis(REPORT_PERIOD_MS),
        )?;
        for callback in ["fault_verdict", "tick"] {
            node.callback_for_name(callback)
                .publishes_entity(&island_mode)?
                .publishes_entity(&route_state)?;
        }
        node.callback_for_name("report")
            .publishes_entity(&island_state)?;
        log_info!(
            &LOGGER,
            "State machine up: T_hold {} ms, B1-B3 guards stubbed false",
            HOLD_BUDGET_MS.load(Ordering::Relaxed)
        );
        Ok(())
    }
}

impl ExecutableNode for StateMachineNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            machine: None,
            // PROVISIONAL: the island self-test is not specified yet, so it
            // passes on the first step.
            input: StateMachineInput {
                self_test_passed: true,
                ..StateMachineInput::default()
            },
            status: None,
            standstill_at: None,
            resend: false,
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "fault_verdict" => {
                if let Ok(msg) = ctx.message::<FaultVerdict>() {
                    state.input.verdict = Some(verdict(&msg));
                    state.step(ctx);
                }
            }
            "odd_status" => {
                if let Ok(msg) = ctx.message::<OddStatus>() {
                    // PROVISIONAL: the HPC is taken as engaged once it
                    // declares a valid domain; the link carries no
                    // operation mode (design V1.0 section 8.1).
                    state.input.engaged |= msg.geofence_valid;
                    state.input.road_class = Some(msg.active_odd.road_class);
                }
            }
            "velocity" => {
                if let Ok(msg) = ctx.message::<VelocityReport>() {
                    state.standstill_at =
                        (msg.longitudinal_velocity.abs() < STANDSTILL_SPEED).then(now);
                }
            }
            "tick" => state.step(ctx),
            "report" => state.report(ctx),
            "stop_reply" => state.stop_reply(ctx),
            _ => {}
        }
    }
}

nros::node!(StateMachineNode);
