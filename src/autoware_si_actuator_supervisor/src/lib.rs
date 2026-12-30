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

//! Island node `N9` `si_actuator_supervisor`: binds
//! `si_nodes::actuator_supervisor` to nano-ros endpoints (README.md).
//!
//! The subscriptions keep the newest command of `I1` and the newest status
//! of `I16` since the previous step; the 100 Hz tick steps the logic and,
//! when it finds the actuators not tracking, publishes the fault to `N8`.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

use autoware_control_msgs::msg::Control;
use autoware_safety_island_msgs::msg::FaultEvent;
use autoware_vehicle_msgs::msg::{
    ActuationReportStamped, ControlModeReport, SteeringReport, VelocityReport,
};
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::actuator_supervisor::{
    ActuatorSupervisor, AxisLimits, Command, ControlMode, SupervisorConfig, SupervisorInput,
};

static LOGGER: Logger = Logger::new("si_actuator_supervisor");

const COMMAND_TOPIC: &str = "/si/command/control_cmd";
const VELOCITY_TOPIC: &str = "/vehicle/status/velocity_status";
const STEERING_TOPIC: &str = "/vehicle/status/steering_status";
const ACTUATION_TOPIC: &str = "/vehicle/status/actuation_status";
const CONTROL_MODE_TOPIC: &str = "/vehicle/status/control_mode";
const FAULT_EVENT_TOPIC: &str = "/si/internal/fault_event";

/// The rate of the `tick` path in the node's contract (design V1.0 section
/// 6.1, 100 Hz).
const TICK_PERIOD_MS: u64 = 10;

/// `FaultEvent.source` of `N9`.
const SOURCE: u16 = 9;

/// The parameters, as `register` read them, in their integer units. `UNSET`
/// until then, or when a parameter is missing or not a number.
const UNSET: u32 = u32::MAX;
const PARAMS: [&str; 16] = [
    "feedback_timeout_ms",
    "command_timeout_ms",
    "availability_debounce_ms",
    "steer_tolerance_mrad",
    "steer_response_time_ms",
    "steer_min_progress_mrad",
    "steer_settle_time_ms",
    "accel_tolerance_mmps2",
    "accel_response_time_ms",
    "accel_min_progress_mmps2",
    "accel_settle_time_ms",
    "accel_window_ms",
    "standstill_speed_mmps",
    "brake_demand_mmps2",
    "brake_report_min_milli",
    "brake_response_time_ms",
];
static VALUES: [AtomicU32; PARAMS.len()] = [const { AtomicU32::new(UNSET) }; PARAMS.len()];

fn read_params(ctx: &NodeContext<'_>) -> bool {
    let mut all = true;
    for (name, slot) in PARAMS.iter().zip(&VALUES) {
        match ctx.param(name).and_then(|v| v.parse::<u32>().ok()) {
            Some(value) if value != UNSET => slot.store(value, Ordering::Relaxed),
            _ => {
                log_error!(&LOGGER, "parameter {} missing or invalid", name);
                all = false;
            }
        }
    }
    all
}

fn value(index: usize) -> Option<u32> {
    match VALUES[index].load(Ordering::Relaxed) {
        UNSET => None,
        value => Some(value),
    }
}

fn millis(index: usize) -> Duration {
    value(index).map_or(Duration::ZERO, |ms| Duration::from_millis(u64::from(ms)))
}

fn thousandths(index: usize) -> f64 {
    value(index).map_or(0.0, |v| f64::from(v) * 1.0e-3)
}

/// The configuration from the parameters. Without all of them every bound
/// is zero, so the first autonomous step reports the actuators not
/// tracking: a supervisor without its bounds must not pass for a quiet one.
fn config() -> SupervisorConfig {
    SupervisorConfig {
        feedback_timeout: millis(0),
        command_timeout: millis(1),
        availability_debounce: millis(2),
        steering: AxisLimits {
            tolerance: thousandths(3),
            response_time: millis(4),
            min_progress: thousandths(5),
            settle_time: millis(6),
        },
        acceleration: AxisLimits {
            tolerance: thousandths(7),
            response_time: millis(8),
            min_progress: thousandths(9),
            settle_time: millis(10),
        },
        acceleration_window: millis(11),
        standstill_speed: thousandths(12),
        brake_demand: thousandths(13),
        brake_report_min: thousandths(14),
        brake_response_time: millis(15),
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

/// The component's state: the logic and the input of its next step.
pub struct State {
    supervisor: Option<ActuatorSupervisor>,
    input: SupervisorInput,
}

impl State {
    fn tick(&mut self, ctx: &mut CallbackCtx<'_>) {
        let supervisor = self
            .supervisor
            .get_or_insert_with(|| ActuatorSupervisor::new(config()));
        let output = supervisor.step(&self.input, now());
        self.input = SupervisorInput::default();
        let (Some(code), Some(cause)) = (output.raised, output.cause) else {
            return;
        };
        log_warn!(&LOGGER, "{}: {}", code.name(), cause.name());
        let mut event = FaultEvent {
            source: SOURCE,
            code: code.as_u32(),
            severity: FaultEvent::SEVERITY_BLACKOUT,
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
}

/// The nano-ros component.
pub struct ActuatorSupervisorNode;

impl Component for ActuatorSupervisorNode {
    const NAME: &'static str = "si_actuator_supervisor";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(1, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let configured = read_params(ctx);
        let mut node = ctx.create_node(NodeOptions::new("si_actuator_supervisor"))?;
        node.callback_group("main")?;
        let _commanded =
            node.create_subscription_for_callback_name::<Control>("commanded", COMMAND_TOPIC)?;
        let _velocity = node.create_subscription_for_callback_name::<VelocityReport>(
            "velocity_status",
            VELOCITY_TOPIC,
        )?;
        let _steering = node.create_subscription_for_callback_name::<SteeringReport>(
            "steering_status",
            STEERING_TOPIC,
        )?;
        let _actuation = node.create_subscription_for_callback_name::<ActuationReportStamped>(
            "actuation_status",
            ACTUATION_TOPIC,
        )?;
        let _control_mode = node.create_subscription_for_callback_name::<ControlModeReport>(
            "control_mode",
            CONTROL_MODE_TOPIC,
        )?;
        let fault_event = node.create_publisher_for_topic::<FaultEvent>(FAULT_EVENT_TOPIC)?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        node.callback_for_name("tick")
            .publishes_entity(&fault_event)?;
        if configured {
            log_info!(
                &LOGGER,
                "Actuator supervisor up: steering tolerance {} mrad, response {} ms",
                VALUES[3].load(Ordering::Relaxed),
                VALUES[4].load(Ordering::Relaxed)
            );
        } else {
            log_error!(
                &LOGGER,
                "Not configured: the first autonomous step reports the actuators not tracking"
            );
        }
        Ok(())
    }
}

impl ExecutableNode for ActuatorSupervisorNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            supervisor: None,
            input: SupervisorInput::default(),
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "commanded" => {
                if let Ok(msg) = ctx.message::<Control>() {
                    let command = Command {
                        steering: f64::from(msg.lateral.steering_tire_angle),
                        acceleration: f64::from(msg.longitudinal.acceleration),
                    };
                    state.input.commanded = Some((now(), command));
                }
            }
            "velocity_status" => {
                if let Ok(msg) = ctx.message::<VelocityReport>() {
                    state.input.speed = Some((now(), f64::from(msg.longitudinal_velocity)));
                }
            }
            "steering_status" => {
                if let Ok(msg) = ctx.message::<SteeringReport>() {
                    state.input.steering = Some((now(), f64::from(msg.steering_tire_angle)));
                }
            }
            "actuation_status" => {
                if let Ok(msg) = ctx.message::<ActuationReportStamped>() {
                    state.input.brake = Some((now(), msg.actuation_report.brake_report));
                }
            }
            "control_mode" => {
                if let Ok(msg) = ctx.message::<ControlModeReport>() {
                    state.input.control_mode = Some(ControlMode::from_wire(msg.mode));
                }
            }
            "tick" => state.tick(ctx),
            _ => {}
        }
    }
}

nros::node!(ActuatorSupervisorNode);
