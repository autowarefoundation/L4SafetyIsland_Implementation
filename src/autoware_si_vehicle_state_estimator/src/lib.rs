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

//! Island node `N4` `si_vehicle_state_estimator`: binds
//! `si_nodes::vehicle_state_estimator` to nano-ros endpoints (README.md).
//!
//! The subscriptions keep the newest chassis status, IMU sample and HPC
//! reference since the previous step; the 100 Hz tick steps the logic and
//! publishes the island's ego state and, when it raises one, a fault to `N8`.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

use autoware_safety_island_msgs::msg::FaultEvent;
use autoware_vehicle_msgs::msg::VelocityReport;
use geometry_msgs::msg::AccelWithCovarianceStamped;
use nav_msgs::msg::Odometry;
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use sensor_msgs::msg::Imu;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::vehicle_state_estimator::{
    ChassisReport, EgoState, EstimatorConfig, EstimatorInput, ImuSample, IslandOnly, Noise, Pose2,
    PoseSource, Reference, VehicleStateEstimator, quaternion_of_yaw, yaw_of_quaternion,
};

static LOGGER: Logger = Logger::new("si_vehicle_state_estimator");

const VELOCITY_TOPIC: &str = "/vehicle/status/velocity_status";
const IMU_TOPIC: &str = "/si/sensing/imu";
const REFERENCE_TOPIC: &str = "/si/verified/kinematic_state";
const KINEMATIC_STATE_TOPIC: &str = "/si/ego/kinematic_state";
const ACCELERATION_TOPIC: &str = "/si/ego/acceleration";
const FAULT_EVENT_TOPIC: &str = "/si/internal/fault_event";

/// The P0 cycle, the rate of the `tick` path in the node's contract.
const TICK_PERIOD_MS: u64 = 10;

/// `FaultEvent.source` of `N4`.
const SOURCE: u16 = 4;

/// The frames of the HPC's localization, which the island's pose continues.
const MAP_FRAME: &str = "map";
const BASE_FRAME: &str = "base_link";

/// The parameters, as `register` read them, in their integer units. `UNSET`
/// until then, or when a parameter is missing or not a number.
const UNSET: u32 = u32::MAX;
const PARAMS: [&str; 13] = [
    "chassis_timeout_ms",
    "imu_timeout_ms",
    "reference_timeout_ms",
    "check_window_ms",
    "max_position_error_mm",
    "max_yaw_error_mrad",
    "max_speed_error_mmps",
    "speed_mismatch_count",
    "speed_sd_mmps",
    "imu_yaw_rate_sd_mradps",
    "chassis_yaw_rate_sd_mradps",
    "imu_acceleration_sd_mmps2",
    "chassis_acceleration_sd_mmps2",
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

/// The configuration from the parameters. Without all of them the chassis
/// timeout is zero, so there is never an ego state.
fn config() -> EstimatorConfig {
    let configured = (0..PARAMS.len()).all(|i| value(i).is_some());
    EstimatorConfig {
        chassis_timeout: if configured {
            millis(0)
        } else {
            Duration::ZERO
        },
        imu_timeout: millis(1),
        reference_timeout: millis(2),
        check_window: millis(3),
        max_position_error: thousandths(4),
        max_yaw_error: thousandths(5),
        max_speed_error: thousandths(6),
        speed_mismatch_count: value(7).unwrap_or(1),
        noise: Noise {
            speed: thousandths(8),
            imu_yaw_rate: thousandths(9),
            chassis_yaw_rate: thousandths(10),
            imu_acceleration: thousandths(11),
            chassis_acceleration: thousandths(12),
        },
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

const fn source_name(source: PoseSource) -> &'static str {
    match source {
        PoseSource::Reference => "pose from the HPC reference",
        PoseSource::Island(IslandOnly::NoReference) => "island-only: no reference yet",
        PoseSource::Island(IslandOnly::ReferenceLost) => "island-only: reference lost",
        PoseSource::Island(IslandOnly::Diverged) => "island-only: reference diverged",
    }
}

fn reference_of(msg: &Odometry) -> Reference {
    let q = &msg.pose.pose.orientation;
    let p = &msg.pose.pose.position;
    Reference {
        pose: Pose2 {
            x: p.x,
            y: p.y,
            yaw: yaw_of_quaternion(q.x, q.y, q.z, q.w),
        },
        speed: msg.twist.twist.linear.x,
        position_variance: msg.pose.covariance[0].max(msg.pose.covariance[7]),
        yaw_variance: msg.pose.covariance[35],
    }
}

/// Row-major index of a 6x6 covariance.
const fn at(row: usize, column: usize) -> usize {
    row * 6 + column
}

fn odometry_of(ego: &EgoState) -> Odometry {
    let mut msg = Odometry::default();
    let _ = msg.header.frame_id.push_str(MAP_FRAME);
    let _ = msg.child_frame_id.push_str(BASE_FRAME);
    msg.pose.pose.position.x = ego.pose.x;
    msg.pose.pose.position.y = ego.pose.y;
    let (z, w) = quaternion_of_yaw(ego.pose.yaw);
    msg.pose.pose.orientation.z = z;
    msg.pose.pose.orientation.w = w;
    msg.pose.covariance[at(0, 0)] = ego.position_variance;
    msg.pose.covariance[at(1, 1)] = ego.position_variance;
    msg.pose.covariance[at(5, 5)] = ego.yaw_variance;
    msg.twist.twist.linear.x = ego.speed;
    msg.twist.twist.angular.z = ego.yaw_rate;
    msg.twist.covariance[at(0, 0)] = ego.speed_variance;
    msg.twist.covariance[at(5, 5)] = ego.yaw_rate_variance;
    msg
}

fn acceleration_of(ego: &EgoState) -> AccelWithCovarianceStamped {
    let mut msg = AccelWithCovarianceStamped::default();
    let _ = msg.header.frame_id.push_str(BASE_FRAME);
    msg.accel.accel.linear.x = ego.acceleration;
    msg.accel.covariance[at(0, 0)] = ego.acceleration_variance;
    msg
}

/// The component's state: the logic and the input of its next step.
pub struct State {
    estimator: Option<VehicleStateEstimator>,
    input: EstimatorInput,
}

impl State {
    fn tick(&mut self, ctx: &mut CallbackCtx<'_>) {
        let estimator = self
            .estimator
            .get_or_insert_with(|| VehicleStateEstimator::new(config()));
        let before = estimator.pose_source();
        let at_step = now();
        let output = estimator.step(&self.input, at_step);
        self.input = EstimatorInput::default();
        if before != output.pose_source {
            log_info!(&LOGGER, "{}", source_name(output.pose_source));
        }
        if let Some(ego) = &output.ego {
            // ROS time, as Autoware stamps it.
            let stamp = nros::Clock::ros_time().now();
            let mut odometry = odometry_of(ego);
            odometry.header.stamp.sec = stamp.sec;
            odometry.header.stamp.nanosec = stamp.nanosec;
            if ctx
                .publish_to_topic::<Odometry, 1024>(KINEMATIC_STATE_TOPIC, &odometry)
                .is_err()
            {
                log_warn!(&LOGGER, "could not publish the kinematic state");
            }
            let mut acceleration = acceleration_of(ego);
            acceleration.header.stamp.sec = stamp.sec;
            acceleration.header.stamp.nanosec = stamp.nanosec;
            if ctx
                .publish_to_topic::<AccelWithCovarianceStamped, 512>(
                    ACCELERATION_TOPIC,
                    &acceleration,
                )
                .is_err()
            {
                log_warn!(&LOGGER, "could not publish the acceleration");
            }
        }
        if let Some(code) = output.raised {
            log_warn!(&LOGGER, "{}", code.name());
            let mut event = FaultEvent {
                source: SOURCE,
                code: code.as_u32(),
                severity: FaultEvent::SEVERITY_DEGRADE,
                ..FaultEvent::default()
            };
            let nanos = at_step.as_nanos();
            event.stamp.sec = i32::try_from(nanos / 1_000_000_000).unwrap_or(i32::MAX);
            event.stamp.nanosec = u32::try_from(nanos % 1_000_000_000).unwrap_or(0);
            if ctx
                .publish_to_topic::<FaultEvent, 64>(FAULT_EVENT_TOPIC, &event)
                .is_err()
            {
                log_warn!(&LOGGER, "could not publish {}", code.name());
            }
        }
    }
}

/// The nano-ros component.
pub struct VehicleStateEstimatorNode;

impl Component for VehicleStateEstimatorNode {
    const NAME: &'static str = "si_vehicle_state_estimator";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(3, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let configured = read_params(ctx);
        let mut node = ctx.create_node(NodeOptions::new("si_vehicle_state_estimator"))?;
        let _velocity = node.create_subscription_for_callback_name::<VelocityReport>(
            "velocity_status",
            VELOCITY_TOPIC,
        )?;
        let _imu = node.create_subscription_for_callback_name::<Imu>("imu", IMU_TOPIC)?;
        let _reference = node.create_subscription_for_callback_name::<Odometry>(
            "reference_kinematic_state",
            REFERENCE_TOPIC,
        )?;
        let kinematic_state = node.create_publisher_for_topic::<Odometry>(KINEMATIC_STATE_TOPIC)?;
        let acceleration =
            node.create_publisher_for_topic::<AccelWithCovarianceStamped>(ACCELERATION_TOPIC)?;
        let fault_event = node.create_publisher_for_topic::<FaultEvent>(FAULT_EVENT_TOPIC)?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        node.callback_for_name("tick")
            .publishes_entity(&kinematic_state)?
            .publishes_entity(&acceleration)?
            .publishes_entity(&fault_event)?;
        if configured {
            log_info!(
                &LOGGER,
                "Vehicle state estimator up: check window {} ms",
                VALUES[3].load(Ordering::Relaxed)
            );
        } else {
            log_error!(&LOGGER, "Not configured: no ego state is published");
        }
        Ok(())
    }
}

impl ExecutableNode for VehicleStateEstimatorNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            estimator: None,
            input: EstimatorInput::default(),
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "velocity_status" => {
                if let Ok(msg) = ctx.message::<VelocityReport>() {
                    let report = ChassisReport {
                        speed: f64::from(msg.longitudinal_velocity),
                        yaw_rate: f64::from(msg.heading_rate),
                    };
                    state.input.chassis = Some((now(), report));
                }
            }
            "imu" => {
                if let Ok(msg) = ctx.message::<Imu>() {
                    let sample = ImuSample {
                        yaw_rate: msg.angular_velocity.z,
                        acceleration: msg.linear_acceleration.x,
                    };
                    state.input.imu = Some((now(), sample));
                }
            }
            "reference_kinematic_state" => {
                if let Ok(msg) = ctx.message::<Odometry>() {
                    state.input.reference = Some((now(), reference_of(&msg)));
                }
            }
            "tick" => state.tick(ctx),
            _ => {}
        }
    }
}

nros::node!(VehicleStateEstimatorNode);
