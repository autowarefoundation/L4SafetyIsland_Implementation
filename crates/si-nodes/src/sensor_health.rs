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

//! `N17` `si_sensor_health`, reduced for WP3: camera validity and the
//! sensing blackout (design V1.0 sections 6.2 and 3.2 B4,
//! WP0-WP3-SafetyFloor.md section 3).
//!
//! The node reads the camera stream (A10) and declares the blackout that
//! triggers B4: `SENSING_BLACKOUT` to `N8` (C20), `SensorValidity` for the
//! camera, and the per-sensor content of `IslandSensorHealth` (badge H).
//!
//! - **Good frame.** A frame that is neither frozen (identical to the
//!   previous one), black nor saturated. [`FrameSampler`] computes these
//!   checks from a strided sample of the frame's bytes; the package calls it
//!   on each frame, and the node only times the results.
//! - **Camera valid** while the last good frame arrived less than the
//!   debounce ago. A camera that stops (unplugged) and one that delivers only
//!   frozen, black or saturated frames lose validity alike, once the debounce
//!   has passed without a good frame. Only a good camera frame restarts the
//!   debounce.
//! - **Blackout.** Declared on the step the debounce has passed without a
//!   good frame: `raised` carries `SENSING_BLACKOUT` on that step only, so
//!   there is one fault event per entry. At boot the debounce runs from the
//!   node's first step: a camera that delivers no good frame within it (one
//!   unplugged at power-on) is a blackout, and until then it is invalid
//!   without one.
//! - **Latching.** The blackout and the camera's invalidity hold for the
//!   drive cycle (the node's lifetime). A good camera frame afterwards does
//!   not lift it, and a lower-ranked sensor never does (section 6.2: the
//!   lower ranks add confidence, never capability). Leaving B4 is `N3`'s
//!   decision, never a sensor that came back.

use core::time::Duration;

use si_core::{FaultCode, Sensor, SensorSet};
use si_hal::Instant;

use crate::StepNode;

/// The node's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorHealthConfig {
    /// How long the camera may go without a good frame before it is invalid
    /// and the blackout is declared. PROVISIONAL: open decision 15. Zero
    /// never validates and declares the blackout on the first step.
    pub debounce: Duration,
    /// The sensors this island carries (`SensorHealth.fitted`).
    pub fitted: SensorSet,
}

impl SensorHealthConfig {
    /// WP3: the camera only, with the contract's 200 ms camera outage as
    /// the debounce. PROVISIONAL: open decision 15.
    pub const WP3: Self = Self {
        debounce: Duration::from_millis(200),
        fitted: SensorSet::EMPTY.with(Sensor::Camera),
    };
}

/// The basic checks of one camera frame, computed by the package.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCheck {
    /// Identical to the previous frame.
    pub frozen: bool,
    /// Black: no usable signal.
    pub black: bool,
    /// Saturated: no usable signal.
    pub saturated: bool,
}

impl FrameCheck {
    /// A frame that passes every check.
    pub const GOOD: Self = Self {
        frozen: false,
        black: false,
        saturated: false,
    };

    /// The first defect of the frame, if any.
    #[must_use]
    pub const fn defect(self) -> Option<Invalidity> {
        if self.black {
            Some(Invalidity::Black)
        } else if self.saturated {
            Some(Invalidity::Saturated)
        } else if self.frozen {
            Some(Invalidity::Frozen)
        } else {
            None
        }
    }
}

/// The pixel layouts the frame checks read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    /// One byte per pixel (`mono8`).
    Mono8,
    /// Three bytes per pixel (`rgb8`).
    Rgb8,
    /// Three bytes per pixel (`bgr8`).
    Bgr8,
}

impl PixelFormat {
    /// The format of a `sensor_msgs/Image` encoding, if the checks read it.
    #[must_use]
    pub fn from_encoding(encoding: &str) -> Option<Self> {
        match encoding {
            "mono8" => Some(Self::Mono8),
            "rgb8" => Some(Self::Rgb8),
            "bgr8" => Some(Self::Bgr8),
            _ => None,
        }
    }

    const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Mono8 => 1,
            Self::Rgb8 | Self::Bgr8 => 3,
        }
    }
}

/// One camera frame as the checks read it: the fields of a
/// `sensor_msgs/Image`, the encoding already resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageView<'a> {
    /// The layout, `None` for an encoding the checks do not read.
    pub format: Option<PixelFormat>,
    /// Pixels per row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Bytes per row.
    pub step: u32,
    /// The pixels, row by row.
    pub data: &'a [u8],
}

/// The parameters of the frame checks. Every value is PROVISIONAL: the
/// design states none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameSampling {
    /// Every `stride`-th pixel, in row order, is sampled. Zero samples none:
    /// every frame is then black.
    pub stride: u32,
    /// A frame whose sampled bytes average this or less is black.
    pub black_max_mean: u8,
    /// A frame whose sampled bytes average this or more is saturated.
    pub saturated_min_mean: u8,
}

/// The cheap checks of a camera frame: the mean of a strided sample of its
/// bytes for black and saturated, and a checksum of the sample against the
/// previous frame's for frozen.
///
/// A frame the checks cannot read (an encoding they do not know, no pixels,
/// or fewer bytes than its size states) is black: it carries no usable
/// signal. Such a frame resets the frozen comparison.
#[derive(Clone, Debug)]
pub struct FrameSampler {
    sampling: FrameSampling,
    previous: Option<u32>,
}

impl FrameSampler {
    /// The checks before the first frame.
    #[must_use]
    pub const fn new(sampling: FrameSampling) -> Self {
        Self {
            sampling,
            previous: None,
        }
    }

    /// The checks of `image`, the frame after the previous call's.
    pub fn check(&mut self, image: &ImageView<'_>) -> FrameCheck {
        let Some((mean, checksum)) = self.sample(image) else {
            self.previous = None;
            return FrameCheck {
                black: true,
                ..FrameCheck::GOOD
            };
        };
        let frozen = self.previous == Some(checksum);
        self.previous = Some(checksum);
        FrameCheck {
            frozen,
            black: mean <= self.sampling.black_max_mean,
            saturated: mean >= self.sampling.saturated_min_mean,
        }
    }

    fn sample(&self, image: &ImageView<'_>) -> Option<(u8, u32)> {
        let bytes = image.format?.bytes_per_pixel();
        let width = usize::try_from(image.width).ok()?;
        let height = usize::try_from(image.height).ok()?;
        let step = usize::try_from(image.step).ok()?;
        let stride = usize::try_from(self.sampling.stride).ok()?;
        if width == 0 || height == 0 || stride == 0 || step < width.checked_mul(bytes)? {
            return None;
        }
        if image.data.len() < step.checked_mul(height)? {
            return None;
        }
        let mut sum = 0_u64;
        let mut count = 0_u64;
        let mut checksum = FNV_OFFSET;
        for pixel in (0..width.checked_mul(height)?).step_by(stride) {
            let start = (pixel / width) * step + (pixel % width) * bytes;
            for byte in image.data.get(start..start + bytes)? {
                sum += u64::from(*byte);
                count += 1;
                checksum = (checksum ^ u32::from(*byte)).wrapping_mul(FNV_PRIME);
            }
        }
        let mean = u8::try_from(sum / count).ok()?;
        Some((mean, checksum))
    }
}

const FNV_OFFSET: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

/// The camera frames that arrived between two steps, folded so that the
/// package keeps a fixed size however many arrive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraFrames {
    last_at: Instant,
    last_defect: Option<Invalidity>,
    good_at: Option<Instant>,
}

impl CameraFrames {
    /// The first frame since the previous step, arrived at `at`.
    #[must_use]
    pub const fn new(at: Instant, check: FrameCheck) -> Self {
        let defect = check.defect();
        Self {
            last_at: at,
            last_defect: defect,
            good_at: if defect.is_none() { Some(at) } else { None },
        }
    }

    /// One more frame, arrived at `at`.
    pub fn add(&mut self, at: Instant, check: FrameCheck) {
        let defect = check.defect();
        if at >= self.last_at {
            self.last_at = at;
            self.last_defect = defect;
        }
        if defect.is_none() {
            self.good_at = Some(self.good_at.map_or(at, |good| good.max(at)));
        }
    }

    /// `frames` with one more frame, arrived at `at`.
    #[must_use]
    pub fn with(frames: Option<Self>, at: Instant, check: FrameCheck) -> Self {
        match frames {
            Some(mut frames) => {
                frames.add(at, check);
                frames
            }
            None => Self::new(at, check),
        }
    }
}

/// What one step reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SensorHealthInput {
    /// The camera frames since the previous step, if any arrived.
    pub camera: Option<CameraFrames>,
    /// The lower-ranked sensors reported available. They are reported in
    /// `IslandSensorHealth` when fitted and never touch the camera or the
    /// blackout. The reduced node ingests none, so its package passes
    /// [`SensorSet::EMPTY`]; the camera in this set is ignored.
    pub lower_ranked: SensorSet,
}

/// Why the camera is invalid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Invalidity {
    /// No frame within the debounce, or none since the node's first step.
    Silent,
    /// The newest frames were frozen.
    Frozen,
    /// The newest frames were black.
    Black,
    /// The newest frames were saturated.
    Saturated,
}

/// One sensor's item of `IslandSensorHealth`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorStatus {
    /// The sensor.
    pub sensor: Sensor,
    /// This island carries it.
    pub fitted: bool,
    /// Fitted and valid.
    pub available: bool,
}

/// The content of `IslandSensorHealth`, one item per sensor, camera first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorHealthReport {
    /// Every sensor of [`Sensor::ALL`], in rank order.
    pub sensors: [SensorStatus; Sensor::ALL.len()],
    /// The sensing blackout is declared.
    pub blackout: bool,
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorHealthOutput {
    /// `SensorValidity.valid` of the camera.
    pub camera_valid: bool,
    /// Why the camera is invalid; the cause at entry while the blackout
    /// holds. `None` while valid.
    pub invalidity: Option<Invalidity>,
    /// `SENSING_BLACKOUT` while the blackout holds
    /// (`SensorValidity.fault_code`).
    pub fault: Option<FaultCode>,
    /// `SENSING_BLACKOUT` on the step of the entry only (`FaultEvent`).
    pub raised: Option<FaultCode>,
    /// The `IslandSensorHealth` content.
    pub report: SensorHealthReport,
}

/// The reduced `N17` logic.
#[derive(Clone, Debug)]
pub struct SensorHealth {
    config: SensorHealthConfig,
    newest_frame: Option<(Instant, Option<Invalidity>)>,
    newest_good: Option<Instant>,
    started: Option<Instant>,
    blackout: Option<Invalidity>,
}

impl SensorHealth {
    /// The node at boot.
    #[must_use]
    pub const fn new(config: SensorHealthConfig) -> Self {
        Self {
            config,
            newest_frame: None,
            newest_good: None,
            started: None,
            blackout: None,
        }
    }

    /// True once the blackout is declared.
    #[must_use]
    pub const fn blackout(&self) -> bool {
        self.blackout.is_some()
    }

    fn within_debounce(&self, now: Instant, at: Instant) -> bool {
        let age = now.checked_nanos_since(at).unwrap_or(0);
        u128::from(age) < self.config.debounce.as_nanos()
    }

    fn take(&mut self, frames: &CameraFrames) {
        if self.newest_frame.is_none_or(|(at, _)| frames.last_at >= at) {
            self.newest_frame = Some((frames.last_at, frames.last_defect));
        }
        if let Some(good) = frames.good_at {
            self.newest_good = Some(self.newest_good.map_or(good, |at| at.max(good)));
        }
    }

    fn cause(&self, now: Instant) -> Invalidity {
        match self.newest_frame {
            Some((at, Some(defect))) if self.within_debounce(now, at) => defect,
            _ => Invalidity::Silent,
        }
    }

    fn report(&self, camera_valid: bool, lower_ranked: SensorSet) -> SensorHealthReport {
        let fitted = self.config.fitted;
        let sensors = Sensor::ALL.map(|sensor| {
            let valid = if sensor == Sensor::Camera {
                camera_valid
            } else {
                lower_ranked.contains(sensor)
            };
            SensorStatus {
                sensor,
                fitted: fitted.contains(sensor),
                available: fitted.contains(sensor) && valid,
            }
        });
        SensorHealthReport {
            sensors,
            blackout: self.blackout.is_some(),
        }
    }
}

impl StepNode for SensorHealth {
    type Input = SensorHealthInput;
    type Output = SensorHealthOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        if let Some(frames) = &input.camera {
            self.take(frames);
        }
        let started = *self.started.get_or_insert(now);
        let mut raised = None;
        let invalidity = match self.blackout {
            Some(cause) => Some(cause),
            None if self
                .newest_good
                .is_some_and(|at| self.within_debounce(now, at)) =>
            {
                None
            }
            None => {
                let cause = self.cause(now);
                if !self.within_debounce(now, self.newest_good.unwrap_or(started)) {
                    self.blackout = Some(cause);
                    raised = Some(FaultCode::SensingBlackout);
                }
                Some(cause)
            }
        };
        let camera_valid = invalidity.is_none();
        SensorHealthOutput {
            camera_valid,
            invalidity,
            fault: self.blackout.map(|_| FaultCode::SensingBlackout),
            raised,
            report: self.report(camera_valid, input.lower_ranked),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::vec::Vec;
    use core::time::Duration;

    use si_core::{FaultCode, Sensor, SensorSet};
    use si_hal::Instant;

    use super::{
        CameraFrames, FrameCheck, Invalidity, SensorHealth, SensorHealthConfig, SensorHealthInput,
        SensorHealthOutput,
    };
    use crate::StepNode;

    const fn ms(ms: u64) -> Instant {
        Instant::from_nanos(ms * 1_000_000)
    }

    /// PROVISIONAL: the WP3 debounce of open decision 15.
    const DEBOUNCE_MS: u64 = 200;

    const GOOD: FrameCheck = FrameCheck::GOOD;

    const FROZEN: FrameCheck = FrameCheck {
        frozen: true,
        black: false,
        saturated: false,
    };

    const BLACK: FrameCheck = FrameCheck {
        frozen: false,
        black: true,
        saturated: false,
    };

    const SATURATED: FrameCheck = FrameCheck {
        frozen: false,
        black: false,
        saturated: true,
    };

    const LOWER_RANKED: SensorSet = SensorSet::EMPTY
        .with(Sensor::Radar)
        .with(Sensor::Ultrasonic)
        .with(Sensor::ImuGnss)
        .with(Sensor::Lidar);

    /// Steps the node every 50 ms with a camera at 10 Hz that the test can
    /// change or silence.
    struct Bench {
        node: SensorHealth,
        lower_ranked: SensorSet,
        outputs: Vec<(Instant, SensorHealthOutput)>,
    }

    impl Bench {
        fn new() -> Self {
            Self::with(SensorHealthConfig::WP3)
        }

        fn with(config: SensorHealthConfig) -> Self {
            Self {
                node: SensorHealth::new(config),
                lower_ranked: SensorSet::EMPTY,
                outputs: Vec::new(),
            }
        }

        /// One step at `at` (ms) after the frames `(ms, check)`.
        fn step(&mut self, at: u64, frames: &[(u64, FrameCheck)]) -> SensorHealthOutput {
            let mut folded = None;
            for (t, check) in frames {
                folded = Some(CameraFrames::with(folded, ms(*t), *check));
            }
            let input = SensorHealthInput {
                camera: folded,
                lower_ranked: self.lower_ranked,
            };
            let output = self.node.step(&input, ms(at));
            self.outputs.push((ms(at), output));
            output
        }

        /// Steps every 50 ms over `(from, to]` (ms) with a frame of `check`
        /// every 100 ms, or none.
        fn run(&mut self, from: u64, to: u64, check: Option<FrameCheck>) -> SensorHealthOutput {
            let mut output = None;
            for t in (from + 50..=to).step_by(50) {
                let frames: Vec<_> = check
                    .filter(|_| t % 100 == 0)
                    .map(|c| (t, c))
                    .into_iter()
                    .collect();
                output = Some(self.step(t, &frames));
            }
            output.expect("at least one step")
        }

        fn raised(&self) -> Vec<Instant> {
            self.outputs
                .iter()
                .filter(|(_, output)| output.raised.is_some())
                .map(|(at, _)| *at)
                .collect()
        }

        /// A good camera since boot, valid at 1 s, last good frame at 1 s.
        fn valid() -> Self {
            let mut bench = Self::new();
            assert!(bench.run(0, 1_000, Some(GOOD)).camera_valid);
            bench
        }
    }

    fn assert_blackout_after_debounce(check: Option<FrameCheck>, cause: Invalidity) {
        let mut bench = Bench::valid();
        let before = bench.run(1_000, 1_000 + DEBOUNCE_MS - 50, check);
        assert!(before.camera_valid, "{cause:?} before the debounce");
        assert_eq!(before.fault, None);
        let output = bench.run(1_000 + DEBOUNCE_MS - 50, 1_000 + DEBOUNCE_MS, check);
        assert!(!output.camera_valid);
        assert_eq!(output.invalidity, Some(cause));
        assert_eq!(output.fault, Some(FaultCode::SensingBlackout));
        assert_eq!(output.raised, Some(FaultCode::SensingBlackout));
        assert!(output.report.blackout);
        assert!(!output.report.sensors[0].available);
        assert_eq!(bench.raised(), [ms(1_000 + DEBOUNCE_MS)]);
    }

    #[test]
    fn camera_unplugged_declares_the_blackout_after_the_debounce() {
        assert_blackout_after_debounce(None, Invalidity::Silent);
    }

    #[test]
    fn frozen_frames_declare_the_blackout_after_the_debounce() {
        assert_blackout_after_debounce(Some(FROZEN), Invalidity::Frozen);
    }

    #[test]
    fn black_frames_declare_the_blackout_after_the_debounce() {
        assert_blackout_after_debounce(Some(BLACK), Invalidity::Black);
    }

    #[test]
    fn saturated_frames_declare_the_blackout_after_the_debounce() {
        assert_blackout_after_debounce(Some(SATURATED), Invalidity::Saturated);
    }

    #[test]
    fn silence_at_its_debounce_edge() {
        let mut bench = Bench::new();
        bench.step(0, &[(0, GOOD)]);
        assert!(
            bench.step(DEBOUNCE_MS - 1, &[]).camera_valid,
            "a millisecond inside the debounce"
        );
        let output = bench.step(DEBOUNCE_MS, &[]);
        assert!(!output.camera_valid);
        assert_eq!(output.raised, Some(FaultCode::SensingBlackout));
    }

    #[test]
    fn the_blackout_is_raised_once_per_entry_and_held() {
        let mut bench = Bench::valid();
        bench.run(1_000, 2_000, None);
        bench.run(2_000, 3_000, Some(BLACK));
        bench.run(3_000, 4_000, Some(FROZEN));
        for (_, output) in bench.outputs.iter().filter(|(at, _)| *at >= ms(1_200)) {
            assert_eq!(output.fault, Some(FaultCode::SensingBlackout));
            assert_eq!(output.invalidity, Some(Invalidity::Silent));
        }
        assert_eq!(bench.raised(), [ms(1_200)]);
    }

    #[test]
    fn the_blackout_is_not_lifted_by_a_lower_ranked_sensor() {
        let mut bench = Bench::with(SensorHealthConfig {
            fitted: LOWER_RANKED.with(Sensor::Camera),
            ..SensorHealthConfig::WP3
        });
        bench.lower_ranked = LOWER_RANKED;
        bench.run(0, 1_000, Some(GOOD));
        let output = bench.run(1_000, 3_000, None);
        assert!(!output.camera_valid);
        assert_eq!(output.fault, Some(FaultCode::SensingBlackout));
        assert!(output.report.blackout);
        for status in &output.report.sensors[1..] {
            assert!(status.fitted && status.available, "{:?}", status.sensor);
        }
        assert_eq!(bench.raised(), [ms(1_200)]);
    }

    #[test]
    fn a_lower_ranked_sensor_does_not_hold_off_the_debounce() {
        let mut bench = Bench::valid();
        bench.lower_ranked = LOWER_RANKED.with(Sensor::Camera);
        bench.run(1_000, 1_000 + DEBOUNCE_MS, Some(BLACK));
        assert_eq!(bench.raised(), [ms(1_000 + DEBOUNCE_MS)]);
    }

    #[test]
    fn the_blackout_is_not_lifted_by_the_camera_coming_back() {
        let mut bench = Bench::valid();
        bench.run(1_000, 1_500, None);
        let output = bench.run(1_500, 3_000, Some(GOOD));
        assert!(!output.camera_valid);
        assert_eq!(output.invalidity, Some(Invalidity::Silent));
        assert_eq!(output.fault, Some(FaultCode::SensingBlackout));
        assert_eq!(bench.raised(), [ms(1_200)]);
    }

    #[test]
    fn a_good_frame_within_the_debounce_restarts_it() {
        let mut bench = Bench::valid();
        bench.step(1_100, &[(1_100, FROZEN)]);
        bench.step(1_150, &[(1_150, GOOD)]);
        assert!(
            bench
                .step(1_300, &[(1_200, BLACK), (1_300, SATURATED)])
                .camera_valid
        );
        let output = bench.step(1_350, &[]);
        assert_eq!(output.invalidity, Some(Invalidity::Saturated));
        assert_eq!(bench.raised(), [ms(1_350)]);
    }

    #[test]
    fn intermittent_bad_frames_do_not_declare_the_blackout() {
        let mut bench = Bench::valid();
        for t in (1_100..=5_000).step_by(100) {
            let check = if t % 200 == 0 { GOOD } else { BLACK };
            assert!(bench.step(t, &[(t, check)]).camera_valid);
        }
        assert_eq!(bench.raised(), []);
    }

    #[test]
    fn a_camera_without_a_good_frame_from_boot_declares_the_blackout_after_the_debounce() {
        let mut bench = Bench::new();
        let output = bench.step(0, &[]);
        assert!(!output.camera_valid);
        assert_eq!(output.invalidity, Some(Invalidity::Silent));
        assert_eq!(output.fault, None);
        let output = bench.step(DEBOUNCE_MS - 1, &[]);
        assert!(!output.camera_valid);
        assert_eq!(output.fault, None, "blackout before the debounce");
        let output = bench.step(DEBOUNCE_MS, &[]);
        assert!(!output.camera_valid);
        assert_eq!(output.invalidity, Some(Invalidity::Silent));
        assert_eq!(output.raised, Some(FaultCode::SensingBlackout));
        assert!(!bench.run(DEBOUNCE_MS, 2_000, Some(GOOD)).camera_valid);
        assert_eq!(bench.raised(), [ms(DEBOUNCE_MS)]);
    }

    #[test]
    fn bad_frames_from_boot_declare_the_blackout_after_the_debounce() {
        let mut bench = Bench::new();
        bench.step(1_000, &[(1_000, FROZEN)]);
        assert_eq!(bench.step(1_150, &[(1_100, FROZEN)]).fault, None);
        let output = bench.step(1_000 + DEBOUNCE_MS, &[(1_150, FROZEN)]);
        assert_eq!(output.invalidity, Some(Invalidity::Frozen));
        assert_eq!(bench.raised(), [ms(1_000 + DEBOUNCE_MS)]);
    }

    #[test]
    fn a_good_frame_within_the_debounce_from_boot_validates() {
        let mut bench = Bench::new();
        assert!(!bench.step(0, &[]).camera_valid);
        assert!(
            bench
                .step(DEBOUNCE_MS - 1, &[(DEBOUNCE_MS - 1, GOOD)])
                .camera_valid
        );
        assert!(bench.step(2 * DEBOUNCE_MS - 2, &[]).camera_valid);
        assert_eq!(bench.raised(), []);
    }

    #[test]
    fn a_stale_defective_frame_reads_as_silence() {
        let mut bench = Bench::valid();
        let output = bench.step(1_500, &[(1_100, SATURATED)]);
        assert_eq!(output.invalidity, Some(Invalidity::Silent));
    }

    #[test]
    fn the_first_defect_of_a_frame_names_the_cause() {
        let all = FrameCheck {
            frozen: true,
            black: true,
            saturated: true,
        };
        assert_eq!(all.defect(), Some(Invalidity::Black));
        let frozen_saturated = FrameCheck {
            black: false,
            ..all
        };
        assert_eq!(frozen_saturated.defect(), Some(Invalidity::Saturated));
        assert_eq!(GOOD.defect(), None);
    }

    #[test]
    fn a_frame_stamped_before_an_earlier_one_does_not_rewind_the_debounce() {
        let mut bench = Bench::new();
        bench.step(1_000, &[(1_000, GOOD)]);
        bench.step(1_100, &[(500, GOOD)]);
        assert!(bench.step(1_199, &[]).camera_valid);
        let mut frames = CameraFrames::new(ms(1_000), GOOD);
        frames.add(ms(900), BLACK);
        assert_eq!(frames, CameraFrames::new(ms(1_000), GOOD));
    }

    #[test]
    fn a_zero_debounce_never_validates() {
        let mut bench = Bench::with(SensorHealthConfig {
            debounce: Duration::ZERO,
            ..SensorHealthConfig::WP3
        });
        assert!(!bench.run(0, 1_000, Some(GOOD)).camera_valid);
        assert_eq!(bench.raised(), [ms(50)]);
    }

    #[test]
    fn the_wp3_report_fits_the_camera_only() {
        let mut bench = Bench::valid();
        bench.lower_ranked = LOWER_RANKED;
        let output = bench.step(1_050, &[]);
        let report = output.report;
        assert_eq!(report.sensors.map(|s| s.sensor), Sensor::ALL);
        assert!(report.sensors[0].fitted && report.sensors[0].available);
        for status in &report.sensors[1..] {
            assert!(!status.fitted && !status.available, "{:?}", status.sensor);
        }
        assert!(!report.blackout);
    }
}

#[cfg(test)]
mod sampler_tests {
    extern crate alloc;

    use alloc::vec;
    use alloc::vec::Vec;

    use super::{FrameCheck, FrameSampler, FrameSampling, ImageView, PixelFormat};

    /// PROVISIONAL test values, as the package's defaults.
    const SAMPLING: FrameSampling = FrameSampling {
        stride: 7,
        black_max_mean: 16,
        saturated_min_mean: 240,
    };

    const BLACK: FrameCheck = FrameCheck {
        frozen: false,
        black: true,
        saturated: false,
    };

    fn rgb(width: u32, height: u32, fill: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let mut data = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let v = fill(x, y);
                data.extend_from_slice(&[v, v, v]);
            }
        }
        data
    }

    fn view(format: Option<PixelFormat>, width: u32, height: u32, data: &[u8]) -> ImageView<'_> {
        let bytes = if format == Some(PixelFormat::Mono8) {
            1
        } else {
            3
        };
        ImageView {
            format,
            width,
            height,
            step: width * bytes,
            data,
        }
    }

    fn pattern(frame: u32) -> impl Fn(u32, u32) -> u8 {
        move |x, y| u8::try_from((x * 7 + y * 13 + frame * 5) % 200 + 28).unwrap_or(0)
    }

    #[test]
    fn changing_frames_are_good() {
        let mut sampler = FrameSampler::new(SAMPLING);
        for frame in 0..10 {
            let data = rgb(16, 16, pattern(frame));
            let check = sampler.check(&view(Some(PixelFormat::Rgb8), 16, 16, &data));
            assert_eq!(check, FrameCheck::GOOD, "frame {frame}");
        }
    }

    #[test]
    fn a_repeated_frame_is_frozen() {
        let mut sampler = FrameSampler::new(SAMPLING);
        let data = rgb(16, 16, pattern(3));
        let image = view(Some(PixelFormat::Bgr8), 16, 16, &data);
        assert!(!sampler.check(&image).frozen);
        assert!(sampler.check(&image).frozen);
        assert!(sampler.check(&image).frozen);
        let next = rgb(16, 16, pattern(4));
        assert!(
            !sampler
                .check(&view(Some(PixelFormat::Bgr8), 16, 16, &next))
                .frozen
        );
    }

    #[test]
    fn dark_and_bright_frames_at_their_thresholds() {
        let mut sampler = FrameSampler::new(SAMPLING);
        let at = |v: u8| rgb(16, 16, move |_, _| v);
        let check = |sampler: &mut FrameSampler, v| {
            sampler.check(&view(Some(PixelFormat::Rgb8), 16, 16, &at(v)))
        };
        assert!(check(&mut sampler, 16).black);
        assert!(!check(&mut sampler, 17).black);
        assert!(!check(&mut sampler, 239).saturated);
        assert!(check(&mut sampler, 240).saturated);
    }

    #[test]
    fn a_mono_frame_is_read_one_byte_per_pixel() {
        let mut sampler = FrameSampler::new(SAMPLING);
        let data: Vec<u8> = (0..64_u32)
            .map(|i| u8::try_from(i + 100).unwrap_or(0))
            .collect();
        let check = sampler.check(&view(Some(PixelFormat::Mono8), 8, 8, &data));
        assert_eq!(check, FrameCheck::GOOD);
    }

    #[test]
    fn row_padding_is_skipped() {
        let mut sampler = FrameSampler::new(FrameSampling {
            stride: 1,
            ..SAMPLING
        });
        let mut data = vec![255_u8; 2 * 8];
        for row in 0..2 {
            data[row * 8..row * 8 + 6].fill(100);
        }
        let image = ImageView {
            format: Some(PixelFormat::Rgb8),
            width: 2,
            height: 2,
            step: 8,
            data: &data,
        };
        assert_eq!(sampler.check(&image), FrameCheck::GOOD);
    }

    #[test]
    fn an_unreadable_frame_is_black_and_resets_frozen() {
        let mut sampler = FrameSampler::new(SAMPLING);
        let data = rgb(16, 16, pattern(1));
        let good = view(Some(PixelFormat::Rgb8), 16, 16, &data);
        sampler.check(&good);
        assert_eq!(sampler.check(&view(None, 16, 16, &data)), BLACK, "encoding");
        assert!(
            !sampler.check(&good).frozen,
            "reset by the unreadable frame"
        );
        assert_eq!(
            sampler.check(&view(Some(PixelFormat::Rgb8), 0, 0, &[])),
            BLACK,
            "empty"
        );
        assert_eq!(
            sampler.check(&view(Some(PixelFormat::Rgb8), 16, 16, &data[..100])),
            BLACK,
            "short"
        );
        let narrow = ImageView { step: 16, ..good };
        assert_eq!(sampler.check(&narrow), BLACK, "step below the width");
        let mut none = FrameSampler::new(FrameSampling {
            stride: 0,
            ..SAMPLING
        });
        assert_eq!(none.check(&good), BLACK, "zero stride");
    }

    #[test]
    fn the_encodings_read() {
        assert_eq!(
            PixelFormat::from_encoding("mono8"),
            Some(PixelFormat::Mono8)
        );
        assert_eq!(PixelFormat::from_encoding("rgb8"), Some(PixelFormat::Rgb8));
        assert_eq!(PixelFormat::from_encoding("bgr8"), Some(PixelFormat::Bgr8));
        assert_eq!(PixelFormat::from_encoding("yuv422"), None);
        assert_eq!(PixelFormat::from_encoding(""), None);
    }
}
