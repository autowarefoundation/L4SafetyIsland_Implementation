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

//! Island node `N7` `si_mrm_planner`: binds `si_nodes::mrm_planner` to
//! nano-ros endpoints (README.md).
//!
//! The subscriptions keep the newest island mode of `N3`, trajectory of `N1`
//! and ego state of `N4` since the previous step; the 50 Hz tick steps the
//! logic and publishes the bounded trajectory for `I13`, the gear for `I1`
//! and the node's state for `N3`.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

use autoware_adapi_v1_msgs::msg::MrmState;
use autoware_planning_msgs::msg::{Trajectory, TrajectoryPoint};
use autoware_safety_island_msgs::msg::IslandMode;
use autoware_vehicle_msgs::msg::GearCommand;
use geometry_msgs::msg::AccelWithCovarianceStamped;
use nav_msgs::msg::Odometry;
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use si_core::island_mode::Mode;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::mrm_planner::{
    Ego, Gear, MrmPlanner, Path, PlannerConfig, PlannerInput, PlannerOutput, Status,
};
use si_nodes::vehicle_state_estimator::quaternion_of_yaw;

static LOGGER: Logger = Logger::new("si_mrm_planner");

const ISLAND_MODE_TOPIC: &str = "/si/internal/island_mode";
const TRAJECTORY_IN_TOPIC: &str = "/si/verified/trajectory";
const KINEMATIC_STATE_TOPIC: &str = "/si/ego/kinematic_state";
const ACCELERATION_TOPIC: &str = "/si/ego/acceleration";
const TRAJECTORY_OUT_TOPIC: &str = "/si/fallback/trajectory";
const GEAR_TOPIC: &str = "/si/fallback/gear_cmd";
const STATE_TOPIC: &str = "/si/internal/mrm_planner/state";

const MAP_FRAME: &str = "map";

/// The rate of the `tick` path in the node's contract (design V1.0 sections
/// 6.1 and 6.3, 50 Hz).
const TICK_PERIOD_MS: u64 = 20;

/// The serialized trajectory: 50 points of 88 bytes and the header.
const TRAJECTORY_BYTES: usize = 5120;

/// The parameters, as `register` read them, in their integer units. `UNSET`
/// until then, or when a parameter is missing or not a number.
const UNSET: u32 = u32::MAX;
const PARAMS: [&str; 10] = [
    "deceleration_mmps2",
    "jerk_mmps3",
    "max_lateral_acceleration_mmps2",
    "max_steering_rate_mradps",
    "wheelbase_mm",
    "max_path_offset_mm",
    "min_point_spacing_mm",
    "standstill_speed_mmps",
    "ego_timeout_ms",
    "path_max_age_ms",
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

/// The configuration from the parameters. Without all of them the bounds
/// and timeouts are zero, so every stop is refused: a planner without its
/// bounds must not emit a trajectory.
fn config() -> PlannerConfig {
    PlannerConfig {
        deceleration: thousandths(0),
        jerk: thousandths(1),
        max_lateral_acceleration: thousandths(2),
        max_steering_rate: thousandths(3),
        wheelbase: thousandths(4),
        max_path_offset: thousandths(5),
        min_point_spacing: thousandths(6),
        standstill_speed: thousandths(7),
        ego_timeout: millis(8),
        path_max_age: millis(9),
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

fn mode_of(wire: u8) -> Option<Mode> {
    Mode::ALL.into_iter().find(|mode| mode.as_u8() == wire)
}

/// The path of a trajectory of `N1`; `None` when a point is not finite.
fn path_of(msg: &Trajectory) -> Option<Path> {
    let mut path = Path::new();
    msg.points
        .iter()
        .all(|p| path.push(p.pose.position.x, p.pose.position.y))
        .then_some(path)
}

/// `builtin_interfaces/Duration` of a time, s, at least zero.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn duration_of(seconds: f64) -> (i32, u32) {
    let seconds = seconds.max(0.0);
    let whole = seconds as i32;
    (whole, ((seconds - f64::from(whole)) * 1.0e9) as u32)
}

const fn state_of(status: Status) -> u16 {
    match status {
        Status::Inactive => MrmState::NORMAL,
        Status::Operating => MrmState::MRM_OPERATING,
        Status::Standstill => MrmState::MRM_SUCCEEDED,
        Status::Refused(_) => MrmState::MRM_FAILED,
    }
}

const fn status_name(status: Status) -> &'static str {
    match status {
        Status::Inactive => "inactive",
        Status::Operating => "ramp running",
        Status::Standstill => "standstill reached",
        Status::Refused(refusal) => refusal.name(),
    }
}

/// The component's state: the logic, the input of its next step and the
/// outgoing trajectory.
pub struct State {
    planner: Option<MrmPlanner>,
    input: PlannerInput,
    status: Option<Status>,
    trajectory: Trajectory,
}

impl State {
    fn tick(&mut self, ctx: &mut CallbackCtx<'_>) {
        let planner = self
            .planner
            .get_or_insert_with(|| MrmPlanner::new(config()));
        let output = planner.step(&self.input, now());
        self.input = PlannerInput::default();
        self.report(&output);
        let stamp = nros::Clock::ros_time().now();

        let mut state = MrmState {
            state: state_of(output.status),
            behavior: if output.status == Status::Inactive {
                MrmState::NONE
            } else {
                MrmState::COMFORTABLE_STOP
            },
            ..MrmState::default()
        };
        state.stamp.sec = stamp.sec;
        state.stamp.nanosec = stamp.nanosec;
        if ctx
            .publish_to_topic::<MrmState, 64>(STATE_TOPIC, &state)
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the state");
        }

        if let Some(gear) = output.gear {
            let mut command = GearCommand {
                command: match gear {
                    Gear::Drive => GearCommand::DRIVE,
                    Gear::Park => GearCommand::PARK,
                },
                ..GearCommand::default()
            };
            command.stamp.sec = stamp.sec;
            command.stamp.nanosec = stamp.nanosec;
            if ctx
                .publish_to_topic::<GearCommand, 64>(GEAR_TOPIC, &command)
                .is_err()
            {
                log_warn!(&LOGGER, "could not publish the gear");
            }
        }

        if let Some(trajectory) = &output.trajectory {
            let msg = &mut self.trajectory;
            msg.header.stamp.sec = stamp.sec;
            msg.header.stamp.nanosec = stamp.nanosec;
            msg.header.frame_id.clear();
            let _ = msg.header.frame_id.push_str(MAP_FRAME);
            msg.points.clear();
            for p in trajectory.as_slice() {
                let mut point = TrajectoryPoint::default();
                let (sec, nanosec) = duration_of(p.time_from_start);
                point.time_from_start.sec = sec;
                point.time_from_start.nanosec = nanosec;
                point.pose.position.x = p.x;
                point.pose.position.y = p.y;
                let (z, w) = quaternion_of_yaw(p.yaw);
                point.pose.orientation.z = z;
                point.pose.orientation.w = w;
                #[allow(clippy::cast_possible_truncation)]
                {
                    point.longitudinal_velocity_mps = p.velocity as f32;
                    point.acceleration_mps2 = p.acceleration as f32;
                    point.heading_rate_rps = p.heading_rate as f32;
                    point.front_wheel_angle_rad = p.front_wheel_angle as f32;
                }
                let _ = msg.points.push(point);
            }
            if ctx
                .publish_to_topic::<Trajectory, TRAJECTORY_BYTES>(TRAJECTORY_OUT_TOPIC, msg)
                .is_err()
            {
                log_warn!(&LOGGER, "could not publish the trajectory");
            }
        }
    }

    fn report(&mut self, output: &PlannerOutput) {
        if self.status == Some(output.status) {
            return;
        }
        self.status = Some(output.status);
        if let Status::Refused(_) = output.status {
            log_warn!(&LOGGER, "stop refused: {}", status_name(output.status));
        } else {
            log_info!(&LOGGER, "{}", status_name(output.status));
        }
    }
}

/// The nano-ros component.
pub struct MrmPlannerNode;

impl Component for MrmPlannerNode {
    const NAME: &'static str = "si_mrm_planner";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(3, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let configured = read_params(ctx);
        let mut node = ctx.create_node(NodeOptions::new("si_mrm_planner"))?;
        node.callback_group("main")?;
        let _island_mode = node.create_subscription_for_callback_name::<IslandMode>(
            "island_mode",
            ISLAND_MODE_TOPIC,
        )?;
        let _trajectory = node.create_subscription_for_callback_name::<Trajectory>(
            "verified_trajectory",
            TRAJECTORY_IN_TOPIC,
        )?;
        let _kinematic_state = node.create_subscription_for_callback_name::<Odometry>(
            "kinematic_state",
            KINEMATIC_STATE_TOPIC,
        )?;
        let _acceleration = node
            .create_subscription_for_callback_name::<AccelWithCovarianceStamped>(
                "acceleration",
                ACCELERATION_TOPIC,
            )?;
        let trajectory = node.create_publisher_for_topic::<Trajectory>(TRAJECTORY_OUT_TOPIC)?;
        let gear = node.create_publisher_for_topic::<GearCommand>(GEAR_TOPIC)?;
        let state = node.create_publisher_for_topic::<MrmState>(STATE_TOPIC)?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        node.callback_for_name("tick")
            .publishes_entity(&trajectory)?
            .publishes_entity(&gear)?
            .publishes_entity(&state)?;
        if configured {
            log_info!(
                &LOGGER,
                "MRM planner up: deceleration {} mm/s^2, jerk {} mm/s^3",
                VALUES[0].load(Ordering::Relaxed),
                VALUES[1].load(Ordering::Relaxed)
            );
        } else {
            log_error!(&LOGGER, "Not configured: every stop is refused");
        }
        Ok(())
    }
}

impl ExecutableNode for MrmPlannerNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            planner: None,
            input: PlannerInput::default(),
            status: None,
            trajectory: Trajectory::default(),
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "island_mode" => {
                if let Ok(msg) = ctx.message::<IslandMode>() {
                    state.input.mode = mode_of(msg.mode);
                }
            }
            "verified_trajectory" => {
                if let Some(path) = ctx.message::<Trajectory>().ok().as_ref().and_then(path_of) {
                    state.input.path = Some((now(), path));
                }
            }
            "kinematic_state" => {
                if let Ok(msg) = ctx.message::<Odometry>() {
                    let p = &msg.pose.pose.position;
                    let ego = Ego {
                        x: p.x,
                        y: p.y,
                        speed: msg.twist.twist.linear.x,
                    };
                    state.input.ego = Some((now(), ego));
                }
            }
            "acceleration" => {
                if let Ok(msg) = ctx.message::<AccelWithCovarianceStamped>() {
                    state.input.acceleration = Some((now(), msg.accel.accel.linear.x));
                }
            }
            "tick" => state.tick(ctx),
            _ => {}
        }
    }
}

nros::node!(MrmPlannerNode);
