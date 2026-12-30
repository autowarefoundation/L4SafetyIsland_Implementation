# autoware_si_sensor_health

## Purpose

Island node `N17` `si_sensor_health`, reduced for WP3 (design V1.0 sections
6.2 and 3.2 B4, [WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md)
section 3): watches the camera (A10, rank 1 and mandatory) and declares the
sensing blackout that triggers B4: `SENSING_BLACKOUT` to `N8` (C20), the
camera's `SensorValidity` for `N8` and `N16`, and `IslandSensorHealth` for the
HPC (badge H). The full node (every sensor, frame rate, blockage,
degradation) comes in WP5.

## Inner-workings / Algorithms

The logic is `si_nodes::sensor_health::SensorHealth`, a pure step function in
`crates/si-nodes`, with its frame checks `si_nodes::sensor_health::FrameSampler`.
This package binds them to nano-ros endpoints: each camera frame is checked
and steps the logic, and a 20 Hz timer steps it without a frame, so a silent
camera is noticed. Every step publishes the camera's validity; the 5 Hz timer
publishes the health report of the newest step.

**Frame checks.** Every `sample_stride`-th pixel, in row order, is read
(`mono8`, `rgb8` and `bgr8`; row padding skipped).

| Check     | When                                                                                                          |
| :-------- | :------------------------------------------------------------------------------------------------------------ |
| black     | The sampled bytes average `black_max_mean` or less                                                            |
| saturated | The sampled bytes average `saturated_min_mean` or more                                                        |
| frozen    | The checksum of the sample equals the previous frame's                                                        |
| black     | Unreadable: another encoding, no pixels, or fewer bytes than its size states, or a frame that does not decode |

An unreadable frame counts as black (no usable signal) and resets the frozen
comparison. A good frame passes every check.

**Validity and blackout.** The camera is valid while its last good frame
arrived less than the debounce ago. A camera that stops (unplugged) and one
that sends only frozen, black or saturated frames lose validity alike; only a
good camera frame restarts the debounce. At boot the debounce runs from the
node's first step, so a camera that sends no good frame within it (unplugged
at power-on) is a blackout too. `SENSING_BLACKOUT` goes to `N8` once, on the
step of the entry, at `SEVERITY_BLACKOUT`.

The blackout and the camera's invalidity hold for the drive cycle (the node's
lifetime). A good camera frame afterwards does not lift it, and a
lower-ranked sensor never does (section 6.2: the lower ranks add confidence,
never capability). Leaving B4 is `N3`'s decision.

| Cause     | `degradation_cause` | When                                                       |
| :-------- | :------------------ | :--------------------------------------------------------- |
| silent    | `CAUSE_SILENT`      | No frame within the debounce, or none since the first step |
| frozen    | `CAUSE_FROZEN`      | The newest frame within the debounce was frozen            |
| black     | `CAUSE_BLACK`       | The newest frame within the debounce was black             |
| saturated | `CAUSE_SATURATED`   | The newest frame within the debounce was saturated         |

While the blackout holds, the cause is the one at its entry.

## Inputs / Outputs

### Input

| Name                       | Type                    | Description                     |
| :------------------------- | :---------------------- | :------------------------------ |
| `/si/sensing/camera/image` | `sensor_msgs/msg/Image` | The forward camera (A10), 10 Hz |

### Output

| Name                           | Type                                                 | Description                                                                        |
| :----------------------------- | :--------------------------------------------------- | :--------------------------------------------------------------------------------- |
| `/si/internal/sensor_validity` | `autoware_safety_island_msgs/msg/SensorValidity`     | The camera's validity and `SENSING_BLACKOUT` while it holds, every step            |
| `/si/internal/fault_event`     | `autoware_safety_island_msgs/msg/FaultEvent`         | `SENSING_BLACKOUT`, source 17, `SEVERITY_BLACKOUT`, on the entry (C20)             |
| `/si/out/sensor_health`        | `autoware_safety_island_msgs/msg/IslandSensorHealth` | One item per sensor, the camera fitted, its availability and cause (badge H), 5 Hz |

Outputs are stamped with ROS time (the fault event with the island's
monotonic time, as `N2` and `N4` stamp theirs); frame arrivals are taken on
the island's monotonic clock. `IslandSensorHealth` carries no blackout flag:
`IslandState` (from `N3`) does. The rates are in the node's contract,
[si_sensor_health.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_sensor_health.contract.yaml).

## Parameters

Declared once in [schema/si_sensor_health.schema.json](schema/si_sensor_health.schema.json),
defaults in [config/si_sensor_health.param.yaml](config/si_sensor_health.param.yaml);
the bringup's branch files set them (`config/<branch>/si_sensor_health.param.yaml`).

| Name                 | Type    | Description                                                |
| :------------------- | :------ | :--------------------------------------------------------- |
| `sample_stride`      | integer | Every `sample_stride`-th pixel is read by the frame checks |
| `black_max_mean`     | integer | A sample averaging this or less (0-255) is black           |
| `saturated_min_mean` | integer | A sample averaging this or more (0-255) is saturated       |

All three are PROVISIONAL (the schema says why). A missing or invalid
parameter leaves the frame checks without a configuration: every frame is
then black, the blackout follows the debounce, and the node logs an error.

The debounce is not a parameter: it is `SensorHealthConfig::WP3` in
`si_nodes::sensor_health`, 200 ms, the camera's QoS deadline in the contract.
A missed deadline runs `declare_blackout`, which steps the logic as the 20 Hz
`tick` does. PROVISIONAL: open decision 15.

## Assumptions / Known limits

- **Operator decisions (#29).** The blackout latches per drive cycle; a
  camera with no good frame within the debounce from boot is a blackout.
- **Open decision 15.** The debounce, and whether silence and bad frames
  share it.
- **Open decision Q5.** Whether `N17` or `N16` owns the blackout
  (PLAN-S32Z2.md section 2.4); this node declares it until then.
- **Frozen needs sensor noise.** A real camera's noise makes two frames
  differ; a perfectly static synthetic image reads as frozen. A change only
  in unsampled pixels reads as frozen too.
- **Frame size.** `sensor_msgs/Image.data` is capped at 768 bytes in
  `nros-codegen.toml` (PROVISIONAL), enough for the host test's 16 x 16 frames.
  The board's camera ingest (WP1) sets the real size.
- **No stamp check.** A frame's age is its arrival, not its stamp.
- **Not in the deployment images yet.** The node is not in
  `system.launch.xml`; the host image `host_test_sensor_health` runs it.

## Build and test

```bash
cargo test -p si-nodes sensor_health                   # the step function and the frame checks
nros run autoware_safety_island_bringup:host_test_sensor_health --expect "sensor_health_script: PASS"
```

The host test plays good frames, then frozen frames, then good frames again,
and checks one `SENSING_BLACKOUT` after the debounce, held. The blackout
latches per drive, so one run tests one cause: frozen. The step function's
unit tests cover unplugged, black and saturated.
