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
//! nano-ros endpoints (README.md).
//!
//! Every design V1.0 section 8.1 row is a validated subscription: nano-ros
//! hands each frame with its integrity verdict, the step function decides,
//! and a verified frame is published unchanged on its `/si/verified/` topic.
//! A rejected one is an `E2E_VERIFY_FAIL` event for `N8`. The section 8.2
//! rows the island produces so far are passed to the HPC unchanged; nano-ros
//! protects them on the way out.

#![no_std]

use autoware_adapi_v1_msgs::msg::OperationModeState;
use autoware_perception_msgs::msg::PredictedObjects;
use autoware_planning_msgs::msg::Trajectory;
use autoware_safety_island_msgs::msg::{
    FaultEvent, HpcCapability, HpcHeartbeat, IslandSensorHealth, IslandState, OddStatus,
    PullOverRefuge, SafetyCorridor, TimeBaseStatus,
};
use autoware_vehicle_msgs::msg::{GearCommand, HazardLightsCommand, TurnIndicatorsCommand};
use geometry_msgs::msg::AccelWithCovarianceStamped;
use nav_msgs::msg::Odometry;
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, EntityId, ExecutableNode, NodeContext,
    NodeOptions, NodeResult,
};
use nros_log::{Logger, log_info, log_warn};
use si_core::FaultCode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::fault_manager::{Port, REACTION_TABLE, Severity};
use si_nodes::safety_gateway::{
    Frame, GatewayInput, Ingress, Integrity, Rejection, SafetyGateway, TimeBaseReport, Verdict,
};

static LOGGER: Logger = Logger::new("si_safety_gateway");

const FAULT_EVENT_TOPIC: &str = "/si/internal/fault_event";
const TIME_BASE_TOPIC: &str = "/si/internal/time_base";
const ISLAND_STATE_TOPIC: &str = "/si/internal/island_state";
const OUT_STATE_TOPIC: &str = "/si/out/state";
const SENSOR_HEALTH_TOPIC: &str = "/si/internal/sensor_health";
const OUT_SENSOR_HEALTH_TOPIC: &str = "/si/out/sensor_health";

/// `FaultEvent.source` of `N1`.
const SOURCE: u16 = 1;

/// The topics of a section 8.1 row: where it comes from, where it goes once
/// verified.
const fn topics(ingress: Ingress) -> (&'static str, &'static str) {
    match ingress {
        Ingress::Heartbeat => ("/si/in/heartbeat", "/si/verified/heartbeat"),
        Ingress::Capability => ("/si/in/capability", "/si/verified/capability"),
        Ingress::OddStatus => ("/si/in/odd_status", "/si/verified/odd_status"),
        Ingress::KinematicState => (
            "/localization/kinematic_state",
            "/si/verified/kinematic_state",
        ),
        Ingress::Acceleration => ("/localization/acceleration", "/si/verified/acceleration"),
        Ingress::GearCmd => ("/control/command/gear_cmd", "/si/verified/gear_cmd"),
        Ingress::TurnIndicatorsCmd => (
            "/control/command/turn_indicators_cmd",
            "/si/verified/turn_indicators_cmd",
        ),
        Ingress::HazardLightsCmd => (
            "/control/command/hazard_lights_cmd",
            "/si/verified/hazard_lights_cmd",
        ),
        Ingress::Trajectory => (
            "/planning/scenario_planning/trajectory",
            "/si/verified/trajectory",
        ),
        Ingress::Corridor => ("/si/in/corridor", "/si/verified/corridor"),
        Ingress::OperationModeState => (
            "/api/operation_mode/state",
            "/si/verified/operation_mode_state",
        ),
        Ingress::Refuge => ("/si/in/refuge", "/si/verified/refuge"),
        Ingress::Objects => (
            "/perception/object_recognition/objects",
            "/si/verified/objects",
        ),
    }
}

/// The payload of the frame being dispatched decodes as the row's type.
///
/// The trajectory and the object list are not decoded: their `.msg` files
/// state no bound, so the generated types hold a default capacity that is
/// both too small for the design's 250 trajectory points and, for the nested
/// object list, megabytes of stack. Their CRC still covers truncation in
/// transit (README.md, known limits).
fn well_formed(ingress: Ingress, ctx: &CallbackCtx<'_>) -> bool {
    match ingress {
        Ingress::Heartbeat => ctx.message::<HpcHeartbeat>().is_ok(),
        Ingress::Capability => ctx.message::<HpcCapability>().is_ok(),
        Ingress::OddStatus => ctx.message::<OddStatus>().is_ok(),
        Ingress::KinematicState => ctx.message::<Odometry>().is_ok(),
        Ingress::Acceleration => ctx.message::<AccelWithCovarianceStamped>().is_ok(),
        Ingress::GearCmd => ctx.message::<GearCommand>().is_ok(),
        Ingress::TurnIndicatorsCmd => ctx.message::<TurnIndicatorsCommand>().is_ok(),
        Ingress::HazardLightsCmd => ctx.message::<HazardLightsCommand>().is_ok(),
        Ingress::Trajectory | Ingress::Objects => true,
        Ingress::Corridor => ctx.message::<SafetyCorridor>().is_ok(),
        Ingress::OperationModeState => ctx.message::<OperationModeState>().is_ok(),
        Ingress::Refuge => ctx.message::<PullOverRefuge>().is_ok(),
    }
}

/// nano-ros's verdict on the frame being dispatched.
fn integrity(ctx: &CallbackCtx<'_>) -> Option<Integrity> {
    ctx.integrity().map(|status| Integrity {
        gap: status.gap,
        duplicate: status.duplicate,
        crc_valid: status.crc_valid,
        publisher_changed: status.publisher_changed,
        age_ms: status.age_ms,
        late: status.late,
    })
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

fn publish_fault(ctx: &CallbackCtx<'_>, code: FaultCode, at: Instant) {
    let mut event = FaultEvent {
        source: SOURCE,
        code: code.as_u32(),
        severity: severity(code).as_u8(),
        ..FaultEvent::default()
    };
    let nanos = at.as_nanos();
    event.stamp.sec = i32::try_from(nanos / 1_000_000_000).unwrap_or(i32::MAX);
    event.stamp.nanosec = u32::try_from(nanos % 1_000_000_000).unwrap_or(0);
    if ctx
        .publish_to_topic::<FaultEvent, 64>(FAULT_EVENT_TOPIC, &event)
        .is_err()
    {
        log_warn!(&LOGGER, "could not publish {}", code.name());
    }
}

/// Publish the payload being dispatched, unchanged, on `topic`.
fn pass_on(ctx: &CallbackCtx<'_>, topic: &str) -> bool {
    ctx.publish_raw(EntityId::new(topic), ctx.payload()).is_ok()
}

/// The component's state: the logic.
pub struct State {
    gateway: SafetyGateway,
}

impl State {
    fn step(&mut self, input: &GatewayInput, ctx: &CallbackCtx<'_>) {
        let at = now();
        let was_valid = self.gateway.time_base_valid();
        let output = self.gateway.step(input, at);
        if was_valid != self.gateway.time_base_valid() {
            log_info!(
                &LOGGER,
                "time base {}",
                if self.gateway.time_base_valid() {
                    "valid: age checks trusted"
                } else {
                    "invalid: age checks reported invalid"
                }
            );
        }
        match output.verdict {
            Some(Verdict::Forward(ingress)) => {
                if !pass_on(ctx, topics(ingress).1) {
                    log_warn!(&LOGGER, "could not forward {}", ingress.name());
                }
            }
            Some(Verdict::Reject(ingress, why)) => log_rejection(ingress, why),
            None => {}
        }
        for code in output.faults() {
            publish_fault(ctx, code, at);
        }
    }
}

fn log_rejection(ingress: Ingress, why: Rejection) {
    match why {
        Rejection::Lost { missing } => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL {}: {} missing",
            ingress.name(),
            missing
        ),
        Rejection::Late {
            age_ms: Some(age_ms),
        } => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL {}: late, {} ms",
            ingress.name(),
            age_ms
        ),
        _ => log_warn!(
            &LOGGER,
            "E2E_VERIFY_FAIL {}: {}",
            ingress.name(),
            why.name()
        ),
    }
}

/// Declare the validated subscription of a section 8.1 row and the
/// publisher of its verified frames.
macro_rules! ingress {
    ($node:expr, $fault_event:expr, $ingress:expr, $ty:ty) => {{
        let (from, to) = topics($ingress);
        let _sub = $node
            .create_subscription_for_callback_name_with_safety::<$ty>($ingress.name(), from)?;
        let verified = $node.create_publisher_for_topic::<$ty>(to)?;
        $node
            .callback_for_name($ingress.name())
            .publishes_entity(&verified)?
            .publishes_entity($fault_event)?;
    }};
}

/// The nano-ros component.
pub struct SafetyGatewayNode;

impl Component for SafetyGatewayNode {
    const NAME: &'static str = "si_safety_gateway";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(16, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let mut node = ctx.create_node(NodeOptions::new("si_safety_gateway"))?;
        node.callback_group("main")?;
        let fault_event = node.create_publisher_for_topic::<FaultEvent>(FAULT_EVENT_TOPIC)?;
        ingress!(node, &fault_event, Ingress::Heartbeat, HpcHeartbeat);
        ingress!(node, &fault_event, Ingress::Capability, HpcCapability);
        ingress!(node, &fault_event, Ingress::OddStatus, OddStatus);
        ingress!(node, &fault_event, Ingress::KinematicState, Odometry);
        ingress!(
            node,
            &fault_event,
            Ingress::Acceleration,
            AccelWithCovarianceStamped
        );
        ingress!(node, &fault_event, Ingress::GearCmd, GearCommand);
        ingress!(
            node,
            &fault_event,
            Ingress::TurnIndicatorsCmd,
            TurnIndicatorsCommand
        );
        ingress!(
            node,
            &fault_event,
            Ingress::HazardLightsCmd,
            HazardLightsCommand
        );
        ingress!(node, &fault_event, Ingress::Trajectory, Trajectory);
        ingress!(node, &fault_event, Ingress::Corridor, SafetyCorridor);
        ingress!(
            node,
            &fault_event,
            Ingress::OperationModeState,
            OperationModeState
        );
        ingress!(node, &fault_event, Ingress::Refuge, PullOverRefuge);
        ingress!(node, &fault_event, Ingress::Objects, PredictedObjects);
        let _time_base = node.create_subscription_for_callback_name::<TimeBaseStatus>(
            "time_base",
            TIME_BASE_TOPIC,
        )?;
        node.callback_for_name("time_base")
            .publishes_entity(&fault_event)?;
        let _island_state = node.create_subscription_for_callback_name::<IslandState>(
            "island_state",
            ISLAND_STATE_TOPIC,
        )?;
        let out_state = node.create_publisher_for_topic::<IslandState>(OUT_STATE_TOPIC)?;
        node.callback_for_name("island_state")
            .publishes_entity(&out_state)?;
        let _sensor_health = node.create_subscription_for_callback_name::<IslandSensorHealth>(
            "sensor_health",
            SENSOR_HEALTH_TOPIC,
        )?;
        let out_sensor_health =
            node.create_publisher_for_topic::<IslandSensorHealth>(OUT_SENSOR_HEALTH_TOPIC)?;
        node.callback_for_name("sensor_health")
            .publishes_entity(&out_sensor_health)?;
        log_info!(
            &LOGGER,
            "Safety gateway up: {} rows verified, age checks invalid until N12 reports a valid time base",
            Ingress::ALL.len()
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
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        let name = callback.as_str();
        if let Some(ingress) = Ingress::from_name(name) {
            let frame = Frame {
                ingress,
                integrity: integrity(ctx),
                well_formed: well_formed(ingress, ctx),
            };
            state.step(
                &GatewayInput {
                    time_base: None,
                    frame: Some(frame),
                },
                ctx,
            );
            return;
        }
        match name {
            "time_base" => {
                // A status that does not decode does not vouch for the time base.
                let report = ctx.message::<TimeBaseStatus>().map_or(
                    TimeBaseReport {
                        valid: false,
                        fault_code: 0,
                    },
                    |msg| TimeBaseReport {
                        valid: msg.valid,
                        fault_code: msg.fault_code,
                    },
                );
                state.step(
                    &GatewayInput {
                        time_base: Some(report),
                        frame: None,
                    },
                    ctx,
                );
            }
            "island_state" => {
                if !pass_on(ctx, OUT_STATE_TOPIC) {
                    log_warn!(&LOGGER, "could not pass on the island state");
                }
            }
            "sensor_health" => {
                if !pass_on(ctx, OUT_SENSOR_HEALTH_TOPIC) {
                    log_warn!(&LOGGER, "could not pass on the sensor health");
                }
            }
            _ => {}
        }
    }
}

nros::node!(SafetyGatewayNode);
