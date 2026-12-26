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

//! Property tests of the reduced `N17` `si_sensor_health` over random camera
//! frame sequences (issue #29): random step gaps, frame arrivals and frame
//! checks, with random lower-ranked sensor reports.

use core::time::Duration;

use proptest::prelude::*;
use si_core::{FaultCode, Sensor, SensorSet};
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::sensor_health::{
    CameraFrames, FrameCheck, SensorHealth, SensorHealthConfig, SensorHealthInput,
    SensorHealthOutput,
};

/// One step: the gap since the previous one (ms), and the frames since then
/// as offsets into that gap with their checks.
#[derive(Clone, Debug)]
struct Step {
    gap_ms: u64,
    frames: Vec<(u64, FrameCheck)>,
    lower_ranked: SensorSet,
}

fn checks() -> impl Strategy<Value = FrameCheck> {
    prop_oneof![
        6 => Just(FrameCheck::GOOD),
        1 => any::<[bool; 3]>().prop_map(|[frozen, black, saturated]| FrameCheck {
            frozen,
            black,
            saturated,
        }),
    ]
}

fn lower_ranked() -> impl Strategy<Value = SensorSet> {
    any::<u8>().prop_map(|bits| {
        Sensor::ALL
            .into_iter()
            .enumerate()
            .filter(|(i, _)| bits & (1 << i) != 0)
            .fold(SensorSet::EMPTY, |set, (_, sensor)| set.with(sensor))
    })
}

prop_compose! {
    fn steps()(
        gap_ms in 1_u64..150,
        frames in proptest::collection::vec((0_u64..150, checks()), 0..4),
        lower_ranked in lower_ranked(),
    ) -> Step {
        let mut frames: Vec<_> = frames
            .into_iter()
            .map(|(offset, check)| (offset % gap_ms, check))
            .collect();
        frames.sort_by_key(|(offset, _)| *offset);
        Step { gap_ms, frames, lower_ranked }
    }
}

fn configs() -> impl Strategy<Value = SensorHealthConfig> {
    (1_u64..400).prop_map(|debounce_ms| SensorHealthConfig {
        debounce: Duration::from_millis(debounce_ms),
        ..SensorHealthConfig::WP3
    })
}

const fn ms(ms: u64) -> Instant {
    Instant::from_nanos(ms * 1_000_000)
}

fn run(
    config: SensorHealthConfig,
    sequence: &[Step],
    lower: impl Fn(&Step) -> SensorSet,
) -> Vec<(Instant, Option<Instant>, SensorHealthOutput)> {
    let mut node = SensorHealth::new(config);
    let mut now = 0;
    let mut newest_good: Option<Instant> = None;
    sequence
        .iter()
        .map(|step| {
            let start = now;
            now += step.gap_ms;
            let mut folded = None;
            for (offset, check) in &step.frames {
                let at = ms(start + 1 + offset);
                folded = Some(CameraFrames::with(folded, at, *check));
                if check.defect().is_none() {
                    newest_good = Some(at);
                }
            }
            let input = SensorHealthInput {
                camera: folded,
                lower_ranked: lower(step),
            };
            (ms(now), newest_good, node.step(&input, ms(now)))
        })
        .collect()
}

fn check_sequence(config: SensorHealthConfig, sequence: &[Step]) {
    let outputs = run(config, sequence, |step| step.lower_ranked);
    let debounce = u64::try_from(config.debounce.as_nanos()).expect("small debounce");
    let mut raised_at = None;
    let first = outputs.first().map_or(0, |(at, _, _)| at.as_nanos());
    for (now, newest_good, output) in &outputs {
        let fresh = newest_good.is_some_and(|at| now.as_nanos() - at.as_nanos() < debounce);
        if let Some(at) = raised_at {
            assert!(!output.camera_valid, "the camera came back after {at:?}");
            assert_eq!(output.fault, Some(FaultCode::SensingBlackout));
            assert_eq!(output.raised, None, "raised twice, first at {at:?}");
            assert!(output.report.blackout);
        } else if now.as_nanos() - newest_good.map_or(first, Instant::as_nanos) >= debounce {
            assert_eq!(
                output.raised,
                Some(FaultCode::SensingBlackout),
                "no blackout at {now:?} after the debounce"
            );
            assert!(!output.camera_valid);
            raised_at = Some(*now);
        } else {
            assert_eq!(output.raised, None, "blackout before the debounce");
            assert_eq!(output.fault, None);
            assert_eq!(output.camera_valid, fresh);
            assert_eq!(output.invalidity.is_none(), fresh);
        }
        assert_eq!(output.report.sensors[0].available, output.camera_valid);
        for status in &output.report.sensors[1..] {
            assert!(!status.fitted && !status.available);
        }
    }
}

fn camera_view(outputs: &[(Instant, Option<Instant>, SensorHealthOutput)]) -> Vec<String> {
    outputs
        .iter()
        .map(|(_, _, output)| {
            format!(
                "{} {:?} {:?} {:?} {}",
                output.camera_valid,
                output.invalidity,
                output.fault,
                output.raised,
                output.report.blackout
            )
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn blackout_over_random_frame_sequences(
        config in configs(),
        sequence in proptest::collection::vec(steps(), 1..300),
    ) {
        check_sequence(config, &sequence);
    }

    #[test]
    fn lower_ranked_sensors_never_change_the_camera_verdict(
        config in configs(),
        sequence in proptest::collection::vec(steps(), 1..300),
    ) {
        let fitted_all = SensorHealthConfig {
            fitted: Sensor::ALL
                .into_iter()
                .fold(SensorSet::EMPTY, SensorSet::with),
            ..config
        };
        let with = run(fitted_all, &sequence, |step| step.lower_ranked);
        let without = run(config, &sequence, |_| SensorSet::EMPTY);
        prop_assert_eq!(camera_view(&with), camera_view(&without));
    }

    #[test]
    fn the_node_is_deterministic(
        config in configs(),
        sequence in proptest::collection::vec(steps(), 1..200),
    ) {
        prop_assert_eq!(
            run(config, &sequence, |step| step.lower_ranked),
            run(config, &sequence, |step| step.lower_ranked)
        );
    }
}
