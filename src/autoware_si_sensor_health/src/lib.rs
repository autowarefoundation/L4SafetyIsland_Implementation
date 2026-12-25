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

//! Island node `N17` `si_sensor_health`, reduced: binds
//! `si_nodes::sensor_health` to nano-ros endpoints (README.md).
//!
//! Each camera frame is checked and steps the logic; a 20 Hz tick steps it
//! too, so a silent camera is noticed. Every step publishes the camera's
//! `SensorValidity` and, on the entry of the blackout, `SENSING_BLACKOUT` to
//! `N8`. The 5 Hz report publishes the newest `IslandSensorHealth`.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};

use autoware_safety_island_msgs::msg::{
    FaultEvent, IslandSensorHealth, SensorHealth as SensorHealthItem, SensorValidity,
};
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info, log_warn};
use sensor_msgs::msg::Image;
use si_core::Sensor;
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::sensor_health::{
    CameraFrames, FrameCheck, FrameSampler, FrameSampling, ImageView, Invalidity, PixelFormat,
    SensorHealth, SensorHealthConfig, SensorHealthInput, SensorHealthOutput, SensorHealthReport,
};

static LOGGER: Logger = Logger::new("si_sensor_health");

const CAMERA_TOPIC: &str = "/si/sensing/camera/image";
const SENSOR_VALIDITY_TOPIC: &str = "/si/internal/sensor_validity";
const FAULT_EVENT_TOPIC: &str = "/si/internal/fault_event";
const SENSOR_HEALTH_TOPIC: &str = "/si/internal/sensor_health";

/// The rate of the `tick` path in the node's contract: a quarter of the
/// debounce, so silence is noticed within one tick of it.
const TICK_PERIOD_MS: u64 = 50;
/// The rate of the `report` path in the node's contract (section 8.2).
const REPORT_PERIOD_MS: u64 = 200;

/// `FaultEvent.source` of `N17`.
const SOURCE: u16 = 17;

/// The parameters as `register` read them. `UNSET` until then, or when a
/// parameter is missing, not a number or out of range.
const UNSET: u32 = u32::MAX;
static SAMPLE_STRIDE: AtomicU32 = AtomicU32::new(UNSET);
static BLACK_MAX_MEAN: AtomicU32 = AtomicU32::new(UNSET);
static SATURATED_MIN_MEAN: AtomicU32 = AtomicU32::new(UNSET);

fn read_param(ctx: &NodeContext<'_>, name: &str, max: u32, slot: &AtomicU32) -> bool {
    match ctx.param(name).and_then(|v| v.parse::<u32>().ok()) {
        Some(value) if value <= max => {
            slot.store(value, Ordering::Relaxed);
            true
        }
        _ => {
            log_error!(&LOGGER, "parameter {} missing or invalid", name);
            false
        }
    }
}

/// The frame checks from the parameters. Without all of them the stride is
/// zero: every frame is then black, and the blackout follows the debounce.
fn sampling() -> FrameSampling {
    let mean = |slot: &AtomicU32| u8::try_from(slot.load(Ordering::Relaxed)).ok();
    match (
        SAMPLE_STRIDE.load(Ordering::Relaxed),
        mean(&BLACK_MAX_MEAN),
        mean(&SATURATED_MIN_MEAN),
    ) {
        (stride, Some(black_max_mean), Some(saturated_min_mean)) if stride != UNSET => {
            FrameSampling {
                stride,
                black_max_mean,
                saturated_min_mean,
            }
        }
        _ => FrameSampling {
            stride: 0,
            black_max_mean: 0,
            saturated_min_mean: u8::MAX,
        },
    }
}

/// The island's monotonic time.
fn now() -> Instant {
    Instant::from_nanos(u64::try_from(nros::time::now().as_nanos()).unwrap_or(u64::MAX))
}

/// ROS time, as Autoware stamps it: nano-ros times a subscription's
/// `max_latency` against that clock.
fn ros_stamp() -> (i32, u32) {
    let stamp = nros::Clock::ros_time().now();
    (stamp.sec, stamp.nanosec)
}

const fn cause(invalidity: Option<Invalidity>) -> u8 {
    match invalidity {
        None => SensorHealthItem::CAUSE_NONE,
        Some(Invalidity::Silent) => SensorHealthItem::CAUSE_SILENT,
        Some(Invalidity::Frozen) => SensorHealthItem::CAUSE_FROZEN,
        Some(Invalidity::Black) => SensorHealthItem::CAUSE_BLACK,
        Some(Invalidity::Saturated) => SensorHealthItem::CAUSE_SATURATED,
    }
}

const fn cause_name(invalidity: Option<Invalidity>) -> &'static str {
    match invalidity {
        None => "valid",
        Some(Invalidity::Silent) => "invalid: silent",
        Some(Invalidity::Frozen) => "invalid: frozen",
        Some(Invalidity::Black) => "invalid: black",
        Some(Invalidity::Saturated) => "invalid: saturated",
    }
}

fn health_msg(report: &SensorHealthReport, invalidity: Option<Invalidity>) -> IslandSensorHealth {
    let mut msg = IslandSensorHealth::default();
    for status in &report.sensors {
        let item = SensorHealthItem {
            sensor: status.sensor as u8,
            fitted: status.fitted,
            available: status.available,
            blocked: false,
            degradation_cause: if status.sensor == Sensor::Camera {
                cause(invalidity)
            } else {
                SensorHealthItem::CAUSE_NONE
            },
        };
        if msg.sensors.push(item).is_err() {
            break;
        }
    }
    let (sec, nanosec) = ros_stamp();
    msg.stamp.sec = sec;
    msg.stamp.nanosec = nanosec;
    msg
}

/// The component's state: the logic, the frame checks and the newest
/// output for the report.
pub struct State {
    node: Option<SensorHealth>,
    sampler: Option<FrameSampler>,
    last: Option<SensorHealthOutput>,
}

impl State {
    fn frame(&mut self, image: Option<&Image>) -> FrameCheck {
        let sampler = self
            .sampler
            .get_or_insert_with(|| FrameSampler::new(sampling()));
        match image {
            Some(image) => sampler.check(&ImageView {
                format: PixelFormat::from_encoding(image.encoding.as_str()),
                width: image.width,
                height: image.height,
                step: image.step,
                data: &image.data,
            }),
            None => sampler.check(&ImageView {
                format: None,
                width: 0,
                height: 0,
                step: 0,
                data: &[],
            }),
        }
    }

    fn step(&mut self, ctx: &mut CallbackCtx<'_>, camera: Option<CameraFrames>) {
        let node = self
            .node
            .get_or_insert_with(|| SensorHealth::new(SensorHealthConfig::WP3));
        let at = now();
        let output = node.step(
            &SensorHealthInput {
                camera,
                ..SensorHealthInput::default()
            },
            at,
        );
        if self
            .last
            .is_none_or(|last| last.invalidity != output.invalidity)
        {
            log_info!(&LOGGER, "camera {}", cause_name(output.invalidity));
        }
        self.last = Some(output);

        let mut validity = SensorValidity {
            sensor: SensorValidity::SENSOR_CAMERA,
            valid: output.camera_valid,
            fault_code: output.fault.map_or(0, |code| code.as_u32()),
            ..SensorValidity::default()
        };
        let (sec, nanosec) = ros_stamp();
        validity.stamp.sec = sec;
        validity.stamp.nanosec = nanosec;
        if ctx
            .publish_to_topic::<SensorValidity, 64>(SENSOR_VALIDITY_TOPIC, &validity)
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the camera validity");
        }

        if let Some(code) = output.raised {
            log_warn!(
                &LOGGER,
                "{}: {}",
                code.name(),
                cause_name(output.invalidity)
            );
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

    fn report(&self, ctx: &mut CallbackCtx<'_>) {
        let Some(output) = self.last else {
            return;
        };
        if ctx
            .publish_to_topic::<IslandSensorHealth, 128>(
                SENSOR_HEALTH_TOPIC,
                &health_msg(&output.report, output.invalidity),
            )
            .is_err()
        {
            log_warn!(&LOGGER, "could not publish the sensor health");
        }
    }
}

/// The nano-ros component.
pub struct SensorHealthNode;

impl Component for SensorHealthNode {
    const NAME: &'static str = "si_sensor_health";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(3, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let configured = [
            read_param(ctx, "sample_stride", UNSET - 1, &SAMPLE_STRIDE),
            read_param(ctx, "black_max_mean", 255, &BLACK_MAX_MEAN),
            read_param(ctx, "saturated_min_mean", 255, &SATURATED_MIN_MEAN),
        ]
        .iter()
        .all(|ok| *ok);
        let mut node = ctx.create_node(NodeOptions::new("si_sensor_health"))?;
        node.callback_group("main")?;
        let _camera =
            node.create_subscription_for_callback_name::<Image>("camera", CAMERA_TOPIC)?;
        let sensor_validity =
            node.create_publisher_for_topic::<SensorValidity>(SENSOR_VALIDITY_TOPIC)?;
        let fault_event = node.create_publisher_for_topic::<FaultEvent>(FAULT_EVENT_TOPIC)?;
        let sensor_health =
            node.create_publisher_for_topic::<IslandSensorHealth>(SENSOR_HEALTH_TOPIC)?;
        let _tick = node
            .create_timer_for_callback_name("tick", TimerDuration::from_millis(TICK_PERIOD_MS))?;
        let _report = node.create_timer_for_callback_name(
            "report",
            TimerDuration::from_millis(REPORT_PERIOD_MS),
        )?;
        node.callback_for_name("camera")
            .publishes_entity(&sensor_validity)?
            .publishes_entity(&fault_event)?;
        node.callback_for_name("tick")
            .publishes_entity(&sensor_validity)?
            .publishes_entity(&fault_event)?;
        node.callback_for_name("declare_blackout")
            .publishes_entity(&sensor_validity)?
            .publishes_entity(&fault_event)?;
        node.callback_for_name("report")
            .publishes_entity(&sensor_health)?;
        if configured {
            log_info!(
                &LOGGER,
                "Sensor health up: camera debounce {} ms (PROVISIONAL), stride {}",
                u64::try_from(SensorHealthConfig::WP3.debounce.as_millis()).unwrap_or(u64::MAX),
                SAMPLE_STRIDE.load(Ordering::Relaxed)
            );
        } else {
            log_error!(
                &LOGGER,
                "Not configured: every camera frame counts as black"
            );
        }
        Ok(())
    }
}

impl ExecutableNode for SensorHealthNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            node: None,
            sampler: None,
            last: None,
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        match callback.as_str() {
            "camera" => {
                let image = ctx.message::<Image>().ok();
                if image.is_none() {
                    log_warn!(&LOGGER, "a camera frame did not decode: counted as black");
                }
                let check = state.frame(image.as_ref());
                state.step(ctx, Some(CameraFrames::new(now(), check)));
            }
            "tick" | "declare_blackout" => state.step(ctx, None),
            "report" => state.report(ctx),
            _ => {}
        }
    }
}

nros::node!(SensorHealthNode);
