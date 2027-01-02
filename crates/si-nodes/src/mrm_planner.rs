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

//! `N7` `si_mrm_planner`: the bounded MRM trajectory and its deceleration
//! ramp (design V1.0 sections 4.2, 6.1 and 6.3; docs/PLAN-S32Z2.md, WP4).
//!
//! When `N3` stages or runs the bounded stop (D17), the node stops the
//! vehicle in its lane along the last valid trajectory `N1` forwarded (B5),
//! and emits, every step, a bounded `Trajectory` for `I13` (E13), the gear
//! for `I1` (E6) and its state, standstill reached included, for `N3` (D17).
//!
//! - **Activation.** The node is active in `MRM_PREPARE`, `MRM_EXECUTE` and
//!   `MRM_COMPLETE`. On activation it freezes the newest trajectory as the
//!   path and starts the ramp from the ego speed and acceleration of `N4`.
//!   Leaving those modes resets it.
//! - **Ramp.** The node owns the MRM longitudinal law (decision Q6; section
//!   3.1 B2 deselects `I9`-`I11`): a jerk-limited deceleration to
//!   standstill, anchored at activation, whose speed never rises.
//! - **Trajectory.** From the ego's projection on the path to the ramp's
//!   stop point, at most [`MAX_TRAJECTORY_POINTS`] points, each carrying the
//!   ramp's speed, acceleration and time and the path's curvature as a front
//!   wheel angle.
//! - **Hard bounds.** Every trajectory is checked before it is emitted
//!   ([`check`], section 9.4: lateral acceleration, steering rate and jerk,
//!   with the deceleration and the point count). A path the ramp cannot
//!   follow inside them is refused, never bent to fit.
//! - **Refusal.** No path, a stale path or ego state, the ego off the path,
//!   a path shorter than the stop, or a bound violated refuses the stop for
//!   the episode: no trajectory and no gear, and the state reports the
//!   failure so `N3` can take B4. The heading of the ego is no substitute
//!   path (section 3.1 B2 withdraws it).
//! - **Standstill.** Once the ramp has ended and the ego speed is at most
//!   the standstill speed, the node reports standstill reached and commands
//!   `PARK`; before that it holds `DRIVE`. The hazard lamps stay with `I7`
//!   (decision Q6).

use core::time::Duration;

use si_core::island_mode::Mode;
use si_hal::Instant;

use crate::StepNode;

/// The most points a path from `N1` holds (design V1.0 section 8.1: the
/// HPC's trajectory, at most 250 points).
pub const MAX_PATH_POINTS: usize = 250;

/// The most points of an emitted trajectory (design V1.0 section 6.3).
pub const MAX_TRAJECTORY_POINTS: usize = 50;

/// The bisection steps that find the ramp's time at a distance.
const BISECTION_STEPS: usize = 48;

/// Slack of the bound checks for floating-point rounding.
const SLACK: f64 = 1.0e-6;

/// A point of the path, in the map frame, m.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point2 {
    /// x, m.
    pub x: f64,
    /// y, m.
    pub y: f64,
}

/// The geometry of a trajectory of `N1`: its points, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Path {
    points: [Point2; MAX_PATH_POINTS],
    len: usize,
}

impl Default for Path {
    fn default() -> Self {
        Self::new()
    }
}

impl Path {
    /// An empty path.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            points: [Point2 { x: 0.0, y: 0.0 }; MAX_PATH_POINTS],
            len: 0,
        }
    }

    /// Appends a point; false when the path is full or the point is not
    /// finite. A point on top of the previous one is skipped.
    pub fn push(&mut self, x: f64, y: f64) -> bool {
        if self.len == MAX_PATH_POINTS || !x.is_finite() || !y.is_finite() {
            return false;
        }
        let repeated = self
            .as_slice()
            .last()
            .is_some_and(|last| libm::hypot(x - last.x, y - last.y) < SLACK);
        if repeated {
            return true;
        }
        self.points[self.len] = Point2 { x, y };
        self.len += 1;
        true
    }

    /// The points.
    #[must_use]
    pub fn as_slice(&self) -> &[Point2] {
        &self.points[..self.len]
    }

    /// The length along the path, m.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.as_slice()
            .windows(2)
            .map(|w| libm::hypot(w[1].x - w[0].x, w[1].y - w[0].y))
            .sum()
    }

    /// The projection of `(x, y)` on the path from segment `from` on: the
    /// segment, the distance along the path and the distance off it.
    fn project(&self, x: f64, y: f64, from: usize) -> Option<Projection> {
        let points = self.as_slice();
        let mut best: Option<Projection> = None;
        let mut start = 0.0;
        for (i, w) in points.windows(2).enumerate() {
            let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
            let length = libm::hypot(dx, dy);
            if i >= from && length > 0.0 {
                let along = (((x - w[0].x) * dx + (y - w[0].y) * dy) / length).clamp(0.0, length);
                let (px, py) = (w[0].x + dx * along / length, w[0].y + dy * along / length);
                let offset = libm::hypot(x - px, y - py);
                if best.is_none_or(|b| offset < b.offset) {
                    best = Some(Projection {
                        segment: i,
                        distance: start + along,
                        offset,
                    });
                }
            }
            start += length;
        }
        best
    }

    /// The point and heading at distance `s` along the path.
    fn at(&self, s: f64) -> (Point2, f64) {
        let points = self.as_slice();
        let mut start = 0.0;
        let mut last = (points.first().copied().unwrap_or_default(), 0.0);
        for w in points.windows(2) {
            let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
            let length = libm::hypot(dx, dy);
            let yaw = libm::atan2(dy, dx);
            if length > 0.0 && s <= start + length {
                let f = ((s - start) / length).clamp(0.0, 1.0);
                return (
                    Point2 {
                        x: w[0].x + dx * f,
                        y: w[0].y + dy * f,
                    },
                    yaw,
                );
            }
            start += length;
            last = (w[1], yaw);
        }
        last
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Projection {
    segment: usize,
    distance: f64,
    offset: f64,
}

/// The ego state of `N4`, as far as `N7` reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ego {
    /// x in the map frame, m.
    pub x: f64,
    /// y in the map frame, m.
    pub y: f64,
    /// The longitudinal speed, m/s.
    pub speed: f64,
}

/// The node's parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlannerConfig {
    /// The ramp's deceleration, m/s^2 and positive; also the bound on it.
    pub deceleration: f64,
    /// The ramp's jerk, m/s^3 and positive; also the bound on it.
    pub jerk: f64,
    /// The bound on the lateral acceleration, m/s^2.
    pub max_lateral_acceleration: f64,
    /// The bound on the front wheel angle's rate, rad/s.
    pub max_steering_rate: f64,
    /// The wheelbase that turns curvature into a front wheel angle, m.
    pub wheelbase: f64,
    /// The farthest the ego may be from the path, m.
    pub max_path_offset: f64,
    /// The least spacing of the trajectory's points, m.
    pub min_point_spacing: f64,
    /// The speed, m/s, at or below which the vehicle stands.
    pub standstill_speed: f64,
    /// The age of the ego state beyond which it is lost.
    pub ego_timeout: Duration,
    /// The oldest the path may be at activation.
    pub path_max_age: Duration,
}

/// What one step reads: the newest message of each input since the previous
/// step, with its arrival time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlannerInput {
    /// `IslandMode.mode` of `N3` (D17).
    pub mode: Option<Mode>,
    /// The last valid trajectory of `N1` (B5), its geometry.
    pub path: Option<(Instant, Path)>,
    /// The ego pose and speed of `N4`.
    pub ego: Option<(Instant, Ego)>,
    /// The ego acceleration of `N4`, m/s^2.
    pub acceleration: Option<(Instant, f64)>,
}

/// A point of the emitted trajectory.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrajectoryPoint {
    /// x in the map frame, m.
    pub x: f64,
    /// y in the map frame, m.
    pub y: f64,
    /// The path's heading, rad.
    pub yaw: f64,
    /// The ramp's speed, m/s.
    pub velocity: f64,
    /// The ramp's acceleration, m/s^2.
    pub acceleration: f64,
    /// The ramp's time to this point from now, s.
    pub time_from_start: f64,
    /// The front wheel angle of the path's curvature, rad.
    pub front_wheel_angle: f64,
    /// The heading rate at the ramp's speed, rad/s.
    pub heading_rate: f64,
}

/// The emitted trajectory: at most [`MAX_TRAJECTORY_POINTS`] points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trajectory {
    points: [TrajectoryPoint; MAX_TRAJECTORY_POINTS],
    len: usize,
}

impl Trajectory {
    const fn new() -> Self {
        Self {
            points: [TrajectoryPoint {
                x: 0.0,
                y: 0.0,
                yaw: 0.0,
                velocity: 0.0,
                acceleration: 0.0,
                time_from_start: 0.0,
                front_wheel_angle: 0.0,
                heading_rate: 0.0,
            }; MAX_TRAJECTORY_POINTS],
            len: 0,
        }
    }

    /// The points.
    #[must_use]
    pub fn as_slice(&self) -> &[TrajectoryPoint] {
        &self.points[..self.len]
    }
}

/// A hard bound of the emitted trajectory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bound {
    /// Between 2 and [`MAX_TRAJECTORY_POINTS`] finite points.
    Points,
    /// The speed is not negative and never rises.
    Velocity,
    /// The acceleration is within `[-deceleration, 0]`.
    Deceleration,
    /// The longitudinal jerk is within the jerk bound.
    Jerk,
    /// The lateral acceleration is within its bound.
    LateralAcceleration,
    /// The front wheel angle's rate is within its bound.
    SteeringRate,
}

/// Why the node refused the stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// No trajectory of `N1` at activation.
    NoPath,
    /// The trajectory at activation was older than its limit.
    StalePath,
    /// The ego state was missing or older than its timeout.
    EgoLost,
    /// The ego was farther from the path than its limit.
    OffPath,
    /// The path ends before the ramp's stop point.
    PathTooShort,
    /// The trajectory broke a hard bound.
    OutOfBounds(Bound),
}

impl Refusal {
    /// The refusal as a log line names it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NoPath => "no trajectory to stop on",
            Self::StalePath => "the trajectory is too old",
            Self::EgoLost => "the ego state is lost",
            Self::OffPath => "the ego is off the path",
            Self::PathTooShort => "the path ends before the stop point",
            Self::OutOfBounds(Bound::Points) => "bound broken: point count",
            Self::OutOfBounds(Bound::Velocity) => "bound broken: speed",
            Self::OutOfBounds(Bound::Deceleration) => "bound broken: deceleration",
            Self::OutOfBounds(Bound::Jerk) => "bound broken: jerk",
            Self::OutOfBounds(Bound::LateralAcceleration) => "bound broken: lateral acceleration",
            Self::OutOfBounds(Bound::SteeringRate) => "bound broken: steering rate",
        }
    }
}

/// The node's state, for `N3` (D17).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    /// Not activated.
    Inactive,
    /// The ramp runs.
    Operating,
    /// The ramp ended and the vehicle stands: standstill reached.
    Standstill,
    /// The stop is refused for this episode.
    Refused(Refusal),
}

/// The gear `N7` commands (E6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gear {
    /// `GearCommand.DRIVE`, held while the vehicle moves.
    Drive,
    /// `GearCommand.PARK`, at standstill.
    Park,
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlannerOutput {
    /// The node's state.
    pub status: Status,
    /// The trajectory for `I13`, while operating or at standstill.
    pub trajectory: Option<Trajectory>,
    /// The gear for `I1`, while operating or at standstill.
    pub gear: Option<Gear>,
}

/// The jerk-limited deceleration to standstill, from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    v0: f64,
    a0: f64,
    jerk: f64,
    peak: f64,
    t1: f64,
    t2: f64,
    t3: f64,
    end: (f64, f64, f64),
    phase_end: [(f64, f64); 2],
}

impl Ramp {
    /// The ramp from speed `v0` and acceleration `a0`. A positive `a0`
    /// starts from zero; a deceleration the speed cannot release without
    /// stopping first is lowered to the one that can.
    fn new(v0: f64, a0: f64, deceleration: f64, jerk: f64) -> Self {
        let v0 = v0.max(0.0);
        let a0 = a0
            .clamp(-deceleration, 0.0)
            .max(-libm::sqrt(2.0 * jerk * v0));
        let trapezoid = v0 + (a0 * a0 - 2.0 * deceleration * deceleration) / (2.0 * jerk);
        let (peak, t2) = if trapezoid >= 0.0 {
            (-deceleration, trapezoid / deceleration)
        } else {
            (-libm::sqrt(f64::midpoint(a0 * a0, 2.0 * jerk * v0)), 0.0)
        };
        let t1 = (a0 - peak) / jerk;
        let t3 = -peak / jerk;
        let mut ramp = Self {
            v0,
            a0,
            jerk,
            peak,
            t1,
            t2,
            t3,
            end: (0.0, 0.0, 0.0),
            phase_end: [(0.0, 0.0); 2],
        };
        let (s1, v1, _) = ramp.state(t1);
        ramp.phase_end[0] = (s1, v1);
        let (s2, v2, _) = ramp.state(t1 + t2);
        ramp.phase_end[1] = (s2, v2);
        let (s3, _, _) = ramp.state(t1 + t2 + t3);
        ramp.end = (t1 + t2 + t3, s3, 0.0);
        ramp
    }

    const fn duration(&self) -> f64 {
        self.end.0
    }

    const fn distance(&self) -> f64 {
        self.end.1
    }

    /// Distance, speed and acceleration at `t` s from the start.
    fn at(&self, t: f64) -> (f64, f64, f64) {
        if t >= self.duration() {
            return (self.distance(), 0.0, 0.0);
        }
        let (s, v, a) = self.state(t.max(0.0));
        (s, v.max(0.0), a)
    }

    fn state(&self, time: f64) -> (f64, f64, f64) {
        let jerk = self.jerk;
        if time <= self.t1 {
            let tau = time;
            return (
                self.v0 * tau + self.a0 * tau * tau / 2.0 - jerk * tau * tau * tau / 6.0,
                self.v0 + self.a0 * tau - jerk * tau * tau / 2.0,
                self.a0 - jerk * tau,
            );
        }
        let (s1, v1) = self.phase_end[0];
        let tau = time - self.t1;
        if tau <= self.t2 {
            return (
                s1 + v1 * tau + self.peak * tau * tau / 2.0,
                v1 + self.peak * tau,
                self.peak,
            );
        }
        let (s2, v2) = self.phase_end[1];
        let tau = (tau - self.t2).min(self.t3);
        (
            s2 + v2 * tau + self.peak * tau * tau / 2.0 + jerk * tau * tau * tau / 6.0,
            v2 + self.peak * tau + jerk * tau * tau / 2.0,
            self.peak + jerk * tau,
        )
    }

    /// The first time from `from` at which the ramp has covered `distance`.
    fn time_at(&self, distance: f64, from: f64) -> f64 {
        if distance >= self.distance() {
            return self.duration().max(from);
        }
        let (mut low, mut high) = (from, self.duration().max(from));
        for _ in 0..BISECTION_STEPS {
            let mid = f64::midpoint(low, high);
            if self.at(mid).0 < distance {
                low = mid;
            } else {
                high = mid;
            }
        }
        high
    }
}

/// The curvature, 1/m, of the circle through three points; zero when they
/// are collinear or two coincide.
fn curvature(a: &TrajectoryPoint, b: &TrajectoryPoint, c: &TrajectoryPoint) -> f64 {
    let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let sides = libm::hypot(b.x - a.x, b.y - a.y)
        * libm::hypot(c.x - b.x, c.y - b.y)
        * libm::hypot(c.x - a.x, c.y - a.y);
    if sides < SLACK {
        0.0
    } else {
        2.0 * cross / sides
    }
}

/// The front wheel angle of the curvature at each point of `points`, from
/// their positions alone: the circle through the point and its neighbours,
/// an end point taking its neighbour's. Fewer than three points are
/// straight.
fn wheel_angles(points: &[TrajectoryPoint], wheelbase: f64, out: &mut [f64]) {
    let n = points.len();
    for slot in out.iter_mut().take(n) {
        *slot = 0.0;
    }
    if n < 3 {
        return;
    }
    for i in 1..n - 1 {
        out[i] = libm::atan(wheelbase * curvature(&points[i - 1], &points[i], &points[i + 1]));
    }
    out[0] = out[1];
    out[n - 1] = out[n - 2];
}

/// Checks `trajectory` against the hard bounds of `config` (design V1.0
/// section 9.4: lateral acceleration, steering rate and jerk, with the
/// deceleration and the point count), from its points alone.
///
/// # Errors
///
/// The first bound broken.
pub fn check(trajectory: &Trajectory, config: &PlannerConfig) -> Result<(), Bound> {
    let points = trajectory.as_slice();
    let finite = points.iter().all(|p| {
        [p.x, p.y, p.velocity, p.acceleration, p.time_from_start]
            .iter()
            .all(|v| v.is_finite())
    });
    if !(2..=MAX_TRAJECTORY_POINTS).contains(&points.len()) || !finite {
        return Err(Bound::Points);
    }
    let mut angles = [0.0; MAX_TRAJECTORY_POINTS];
    wheel_angles(points, config.wheelbase, &mut angles);
    for (i, p) in points.iter().enumerate() {
        if p.velocity < -SLACK {
            return Err(Bound::Velocity);
        }
        if p.acceleration < -config.deceleration - SLACK || p.acceleration > SLACK {
            return Err(Bound::Deceleration);
        }
        let curvature = libm::tan(angles[i]) / config.wheelbase;
        if p.velocity * p.velocity * libm::fabs(curvature) > config.max_lateral_acceleration + SLACK
        {
            return Err(Bound::LateralAcceleration);
        }
    }
    for (w, a) in points.windows(2).zip(angles.windows(2)) {
        let dt = w[1].time_from_start - w[0].time_from_start;
        if w[1].velocity > w[0].velocity + SLACK || dt < -SLACK {
            return Err(Bound::Velocity);
        }
        let (da, dd) = (
            libm::fabs(w[1].acceleration - w[0].acceleration),
            libm::fabs(a[1] - a[0]),
        );
        if dt > SLACK {
            if da / dt > config.jerk + SLACK {
                return Err(Bound::Jerk);
            }
            if dd / dt > config.max_steering_rate + SLACK {
                return Err(Bound::SteeringRate);
            }
        } else if da > SLACK {
            return Err(Bound::Jerk);
        } else if dd > SLACK {
            return Err(Bound::SteeringRate);
        }
    }
    Ok(())
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

fn fresh<T: Copy>(now: Instant, sample: Option<(Instant, T)>, limit: Duration) -> Option<T> {
    sample
        .filter(|(at, _)| now.checked_nanos_since(*at).unwrap_or(0) <= nanos(limit))
        .map(|(_, value)| value)
}

#[allow(clippy::cast_precision_loss)]
fn seconds(now: Instant, since: Instant) -> f64 {
    now.checked_nanos_since(since).unwrap_or(0) as f64 * 1.0e-9
}

/// The stop of one episode, from activation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Episode {
    since: Instant,
    ramp: Ramp,
    segment: usize,
    standstill: bool,
}

/// True in the modes in which `N3` runs the bounded stop.
#[must_use]
pub const fn activates(mode: Mode) -> bool {
    matches!(
        mode,
        Mode::MrmPrepare | Mode::MrmExecute | Mode::MrmComplete
    )
}

/// The `N7` logic.
#[derive(Clone, Debug)]
pub struct MrmPlanner {
    config: PlannerConfig,
    mode: Option<Mode>,
    path: Option<(Instant, Path)>,
    ego: Option<(Instant, Ego)>,
    acceleration: Option<(Instant, f64)>,
    episode: Option<Episode>,
    refusal: Option<Refusal>,
}

impl MrmPlanner {
    /// The node at boot.
    #[must_use]
    pub const fn new(config: PlannerConfig) -> Self {
        Self {
            config,
            mode: None,
            path: None,
            ego: None,
            acceleration: None,
            episode: None,
            refusal: None,
        }
    }

    fn take(&mut self, input: &PlannerInput) {
        if input.mode.is_some() {
            self.mode = input.mode;
        }
        if input.path.is_some() && self.episode.is_none() && self.refusal.is_none() {
            self.path = input.path;
        }
        if input.ego.is_some() {
            self.ego = input.ego;
        }
        if input.acceleration.is_some() {
            self.acceleration = input.acceleration;
        }
    }

    fn start(&self, now: Instant) -> Result<Episode, Refusal> {
        let config = &self.config;
        let (at, _) = self.path.ok_or(Refusal::NoPath)?;
        if now.checked_nanos_since(at).unwrap_or(0) > nanos(config.path_max_age) {
            return Err(Refusal::StalePath);
        }
        let ego = fresh(now, self.ego, config.ego_timeout).ok_or(Refusal::EgoLost)?;
        let a0 = fresh(now, self.acceleration, config.ego_timeout).unwrap_or(0.0);
        Ok(Episode {
            since: now,
            ramp: Ramp::new(ego.speed, a0, config.deceleration, config.jerk),
            segment: 0,
            standstill: false,
        })
    }

    fn plan(&self, episode: &mut Episode, now: Instant) -> Result<Trajectory, Refusal> {
        let config = &self.config;
        let (_, path) = self.path.as_ref().ok_or(Refusal::NoPath)?;
        let ego = fresh(now, self.ego, config.ego_timeout).ok_or(Refusal::EgoLost)?;
        let projection = path
            .project(ego.x, ego.y, episode.segment)
            .ok_or(Refusal::PathTooShort)?;
        if projection.offset > config.max_path_offset {
            return Err(Refusal::OffPath);
        }
        episode.segment = projection.segment;

        let ramp = &episode.ramp;
        let t = seconds(now, episode.since);
        let (s_plan, _, _) = ramp.at(t);
        let remaining = (ramp.distance() - s_plan).max(0.0);
        let span = remaining.max(config.min_point_spacing);
        if projection.distance + span > path.length() + SLACK {
            return Err(Refusal::PathTooShort);
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let n = ((libm::ceil(span / config.min_point_spacing) as usize) + 1)
            .clamp(2, MAX_TRAJECTORY_POINTS);
        #[allow(clippy::cast_precision_loss)]
        let spacing = span / (n - 1) as f64;

        let mut trajectory = Trajectory::new();
        let mut at = t;
        for k in 0..n {
            #[allow(clippy::cast_precision_loss)]
            let along = spacing * k as f64;
            at = ramp.time_at(s_plan + along, at);
            let (_, velocity, acceleration) = ramp.at(at);
            let (point, yaw) = path.at(projection.distance + along);
            trajectory.points[k] = TrajectoryPoint {
                x: point.x,
                y: point.y,
                yaw,
                velocity,
                acceleration,
                time_from_start: at - t,
                front_wheel_angle: 0.0,
                heading_rate: 0.0,
            };
        }
        trajectory.len = n;
        let mut angles = [0.0; MAX_TRAJECTORY_POINTS];
        wheel_angles(trajectory.as_slice(), config.wheelbase, &mut angles);
        for (point, angle) in trajectory.points.iter_mut().zip(angles).take(n) {
            point.front_wheel_angle = angle;
            point.heading_rate = point.velocity * libm::tan(angle) / config.wheelbase;
        }
        check(&trajectory, config).map_err(Refusal::OutOfBounds)?;
        if t >= ramp.duration() && libm::fabs(ego.speed) <= config.standstill_speed {
            episode.standstill = true;
        }
        Ok(trajectory)
    }

    fn evaluate(&mut self, now: Instant) -> PlannerOutput {
        let inactive = PlannerOutput {
            status: Status::Inactive,
            trajectory: None,
            gear: None,
        };
        if !self.mode.is_some_and(activates) {
            self.episode = None;
            self.refusal = None;
            return inactive;
        }
        if let Some(refusal) = self.refusal {
            return PlannerOutput {
                status: Status::Refused(refusal),
                ..inactive
            };
        }
        let planned = match self.episode {
            Some(episode) => Ok(episode),
            None => self.start(now),
        }
        .and_then(|mut episode| {
            let trajectory = self.plan(&mut episode, now)?;
            Ok((episode, trajectory))
        });
        match planned {
            Ok((episode, trajectory)) => {
                self.episode = Some(episode);
                let (status, gear) = if episode.standstill {
                    (Status::Standstill, Gear::Park)
                } else {
                    (Status::Operating, Gear::Drive)
                };
                PlannerOutput {
                    status,
                    trajectory: Some(trajectory),
                    gear: Some(gear),
                }
            }
            Err(refusal) => {
                self.episode = None;
                self.refusal = Some(refusal);
                PlannerOutput {
                    status: Status::Refused(refusal),
                    ..inactive
                }
            }
        }
    }
}

impl StepNode for MrmPlanner {
    type Input = PlannerInput;
    type Output = PlannerOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        self.take(input);
        self.evaluate(now)
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::vec::Vec;
    use core::time::Duration;

    use si_core::island_mode::Mode;
    use si_hal::Instant;

    use super::{
        Bound, Ego, Gear, MAX_TRAJECTORY_POINTS, MrmPlanner, Path, PlannerConfig, PlannerInput,
        Ramp, Refusal, Status, Trajectory, TrajectoryPoint, check,
    };
    use crate::StepNode;

    const fn ms(ms: u64) -> Instant {
        Instant::from_nanos(ms * 1_000_000)
    }

    const CONFIG: PlannerConfig = PlannerConfig {
        deceleration: 2.0,
        jerk: 1.0,
        max_lateral_acceleration: 2.0,
        max_steering_rate: 0.3,
        wheelbase: 2.79,
        max_path_offset: 1.0,
        min_point_spacing: 1.0,
        standstill_speed: 0.1,
        ego_timeout: Duration::from_millis(100),
        path_max_age: Duration::from_millis(1_000),
    };

    fn straight(length: f64) -> Path {
        let mut path = Path::new();
        let mut s = 0.0;
        while s <= length {
            assert!(path.push(s, 0.0));
            s += 1.0;
        }
        path
    }

    /// A straight run of `lead` m, then an arc of radius `radius`.
    fn arc(lead: f64, radius: f64, length: f64) -> Path {
        let mut path = Path::new();
        let mut s = 0.0;
        while s <= length {
            let (x, y) = if s <= lead {
                (s, 0.0)
            } else {
                let angle = (s - lead) / radius;
                (
                    lead + radius * libm::sin(angle),
                    radius * (1.0 - libm::cos(angle)),
                )
            };
            assert!(path.push(x, y));
            s += 1.0;
        }
        path
    }

    /// A vehicle the test steps at 50 Hz, placed on the path at the ramp's
    /// own speed: perfect tracking.
    struct Rig {
        node: MrmPlanner,
        t: u64,
        path: Path,
        mode: Mode,
        s: f64,
        speed: f64,
        acceleration: f64,
        offset: f64,
        ego_silent: bool,
    }

    impl Rig {
        fn new(path: &Path, speed: f64) -> Self {
            Self {
                node: MrmPlanner::new(CONFIG),
                t: 0,
                path: *path,
                mode: Mode::AdsActive,
                s: 0.0,
                speed,
                acceleration: 0.0,
                offset: 0.0,
                ego_silent: false,
            }
        }

        fn step(&mut self) -> super::PlannerOutput {
            self.t += 20;
            let now = ms(self.t);
            let (point, yaw) = self.path.at(self.s);
            let ego = Ego {
                x: point.x - libm::sin(yaw) * self.offset,
                y: point.y + libm::cos(yaw) * self.offset,
                speed: self.speed,
            };
            let input = PlannerInput {
                mode: Some(self.mode),
                path: Some((now, self.path)),
                ego: (!self.ego_silent).then_some((now, ego)),
                acceleration: Some((now, self.acceleration)),
            };
            let output = self.node.step(&input, now);
            if let Some(trajectory) = &output.trajectory {
                let first = trajectory.as_slice()[0];
                self.speed = first.velocity;
                self.acceleration = first.acceleration;
            }
            self.s += self.speed * 0.02;
            output
        }

        /// Steps until `until` ms; every output.
        fn run(&mut self, until: u64) -> Vec<super::PlannerOutput> {
            let mut outputs = Vec::new();
            while self.t < until {
                outputs.push(self.step());
            }
            outputs
        }
    }

    #[test]
    fn inactive_outside_the_bounded_stop() {
        let mut rig = Rig::new(&straight(200.0), 10.0);
        for mode in [
            Mode::Standby,
            Mode::AdsActive,
            Mode::Degraded,
            Mode::LaneKeepHold,
            Mode::EmergencyStop,
            Mode::SafeStop,
        ] {
            rig.mode = mode;
            let output = rig.step();
            assert_eq!(output.status, Status::Inactive, "{mode:?}");
            assert_eq!(output.trajectory, None);
            assert_eq!(output.gear, None);
        }
    }

    #[test]
    fn a_stop_on_a_straight_lane_reaches_standstill_and_parks() {
        let mut rig = Rig::new(&straight(200.0), 15.0);
        rig.run(1_000);
        let start = rig.s;
        rig.mode = Mode::MrmPrepare;
        let first = rig.step();
        assert_eq!(first.status, Status::Operating);
        assert_eq!(first.gear, Some(Gear::Drive));
        rig.mode = Mode::MrmExecute;
        let outputs = rig.run(30_000);
        let standstill = outputs
            .iter()
            .position(|o| o.status == Status::Standstill)
            .expect("standstill reached");
        assert!(
            outputs[..standstill]
                .iter()
                .all(|o| o.status == Status::Operating)
        );
        assert!(
            outputs[standstill..]
                .iter()
                .all(|o| o.gear == Some(Gear::Park))
        );
        // 15 m/s at 2 m/s^2 with 1 m/s^3 ramps: 7.5 s of braking plus 2 s.
        let at = 1_020 + 20 * standstill as u64;
        assert!((10_000..=10_800).contains(&at), "{at}");
        // The ramp's distance: 28.7 m, 41.3 m and 1.3 m over its phases.
        let distance = rig.s - start;
        assert!((70.0..=72.5).contains(&distance), "{distance}");
    }

    #[test]
    fn the_speed_never_rises_and_the_jerk_stays_bounded_across_steps() {
        let mut rig = Rig::new(&arc(20.0, 200.0, 240.0), 12.0);
        rig.acceleration = -0.6;
        rig.mode = Mode::MrmExecute;
        let outputs = rig.run(15_000);
        let firsts: Vec<TrajectoryPoint> = outputs
            .iter()
            .map(|o| o.trajectory.expect("a trajectory").as_slice()[0])
            .collect();
        for w in firsts.windows(2) {
            assert!(w[1].velocity <= w[0].velocity + 1e-9);
            assert!((w[1].acceleration - w[0].acceleration).abs() <= CONFIG.jerk * 0.02 + 1e-9);
        }
    }

    #[test]
    fn the_trajectory_has_at_most_fifty_points_ending_at_standstill() {
        let mut rig = Rig::new(&straight(240.0), 16.7);
        rig.mode = Mode::MrmExecute;
        let output = rig.step();
        let points = output.trajectory.expect("a trajectory");
        let points = points.as_slice();
        assert_eq!(points.len(), MAX_TRAJECTORY_POINTS);
        assert_eq!(points.last().expect("a point").velocity, 0.0);
        assert!(
            points
                .windows(2)
                .all(|w| w[1].time_from_start >= w[0].time_from_start)
        );
    }

    #[test]
    fn a_curve_too_tight_for_the_speed_is_refused_for_the_episode() {
        // 15 m/s on a 50 m radius: 4.5 m/s^2 of lateral acceleration.
        let mut rig = Rig::new(&arc(0.0, 50.0, 200.0), 15.0);
        rig.mode = Mode::MrmExecute;
        let output = rig.step();
        assert_eq!(
            output.status,
            Status::Refused(Refusal::OutOfBounds(Bound::LateralAcceleration))
        );
        assert_eq!(output.trajectory, None);
        assert_eq!(output.gear, None);
        rig.speed = 1.0;
        let later = rig.step();
        assert_eq!(later.status, output.status);
        assert_eq!(later.trajectory, None);
    }

    #[test]
    fn the_same_curve_at_a_low_speed_is_driven() {
        let mut rig = Rig::new(&arc(0.0, 50.0, 200.0), 8.0);
        rig.mode = Mode::MrmExecute;
        let outputs = rig.run(10_000);
        assert!(outputs.iter().all(|o| o.trajectory.is_some()));
    }

    #[test]
    fn a_kink_is_a_steering_rate_violation() {
        let mut path = straight(20.0);
        for i in 1..=100 {
            assert!(path.push(20.0 + f64::from(i) * 0.7, f64::from(i) * 0.7));
        }
        let mut rig = Rig::new(&path, 10.0);
        rig.mode = Mode::MrmExecute;
        let output = rig.step();
        assert!(
            matches!(
                output.status,
                Status::Refused(Refusal::OutOfBounds(
                    Bound::SteeringRate | Bound::LateralAcceleration
                ))
            ),
            "{:?}",
            output.status
        );
    }

    #[test]
    fn a_path_shorter_than_the_stop_is_refused() {
        let mut rig = Rig::new(&straight(40.0), 15.0);
        rig.mode = Mode::MrmExecute;
        assert_eq!(rig.step().status, Status::Refused(Refusal::PathTooShort));
    }

    #[test]
    fn the_ego_off_the_path_is_refused() {
        let mut rig = Rig::new(&straight(200.0), 10.0);
        rig.offset = 1.5;
        rig.mode = Mode::MrmExecute;
        assert_eq!(rig.step().status, Status::Refused(Refusal::OffPath));
    }

    #[test]
    fn a_lost_ego_state_is_refused() {
        let mut rig = Rig::new(&straight(200.0), 10.0);
        rig.mode = Mode::MrmExecute;
        assert_eq!(rig.step().status, Status::Operating);
        rig.ego_silent = true;
        let outputs = rig.run(rig.t + 200);
        assert!(
            outputs
                .iter()
                .any(|o| o.status == Status::Refused(Refusal::EgoLost))
        );
    }

    #[test]
    fn no_path_or_a_stale_path_is_refused() {
        let mut node = MrmPlanner::new(CONFIG);
        let ego = Some((ms(10), Ego::default()));
        let input = PlannerInput {
            mode: Some(Mode::MrmExecute),
            ego,
            ..PlannerInput::default()
        };
        assert_eq!(
            node.step(&input, ms(10)).status,
            Status::Refused(Refusal::NoPath)
        );

        let mut node = MrmPlanner::new(CONFIG);
        let path = PlannerInput {
            mode: Some(Mode::AdsActive),
            path: Some((ms(0), straight(100.0))),
            ..PlannerInput::default()
        };
        assert_eq!(node.step(&path, ms(0)).status, Status::Inactive);
        let late = PlannerInput {
            mode: Some(Mode::MrmExecute),
            ego: Some((ms(1_500), Ego::default())),
            ..PlannerInput::default()
        };
        assert_eq!(
            node.step(&late, ms(1_500)).status,
            Status::Refused(Refusal::StalePath)
        );
    }

    #[test]
    fn leaving_the_bounded_stop_resets_the_refusal() {
        let mut rig = Rig::new(&straight(200.0), 10.0);
        rig.offset = 1.5;
        rig.mode = Mode::MrmExecute;
        assert_eq!(rig.step().status, Status::Refused(Refusal::OffPath));
        rig.mode = Mode::AdsActive;
        assert_eq!(rig.step().status, Status::Inactive);
        rig.offset = 0.0;
        rig.mode = Mode::MrmExecute;
        assert_eq!(rig.step().status, Status::Operating);
    }

    #[test]
    fn the_path_is_frozen_at_activation() {
        let mut rig = Rig::new(&straight(200.0), 10.0);
        rig.mode = Mode::MrmExecute;
        assert_eq!(rig.step().status, Status::Operating);
        let mut other = Path::new();
        assert!(other.push(0.0, 50.0));
        assert!(other.push(100.0, 50.0));
        let before = rig.node.path;
        let input = PlannerInput {
            path: Some((ms(rig.t), other)),
            ..PlannerInput::default()
        };
        rig.node.take(&input);
        assert_eq!(rig.node.path, before);
    }

    #[test]
    fn at_standstill_the_trajectory_is_two_points_at_rest() {
        let mut rig = Rig::new(&straight(200.0), 0.0);
        rig.mode = Mode::MrmComplete;
        let output = rig.step();
        assert_eq!(output.status, Status::Standstill);
        assert_eq!(output.gear, Some(Gear::Park));
        let trajectory = output.trajectory.expect("a trajectory");
        assert_eq!(trajectory.as_slice().len(), 2);
        assert!(trajectory.as_slice().iter().all(|p| p.velocity == 0.0));
    }

    #[test]
    fn the_ramp_is_continuous_and_reaches_standstill() {
        for (v0, a0) in [
            (15.0, 0.0),
            (15.0, -1.5),
            (2.0, -1.8),
            (0.5, 0.0),
            (20.0, 1.0),
        ] {
            let ramp = Ramp::new(v0, a0, 2.0, 1.0);
            let mut previous = ramp.at(0.0);
            assert!(previous.2 <= 0.0);
            let mut t = 0.0;
            while t < ramp.duration() + 1.0 {
                t += 0.001;
                let now = ramp.at(t);
                assert!(now.1 <= previous.1 + 1e-9, "{v0} {a0} {t}");
                assert!(now.0 >= previous.0 - 1e-9);
                assert!(
                    (now.2 - previous.2).abs() <= 1.0 * 0.001 + 1e-9,
                    "{v0} {a0} {t}"
                );
                assert!(now.2 >= -2.0 - 1e-9);
                previous = now;
            }
            assert_eq!(previous.1, 0.0);
            assert!((ramp.at(ramp.duration() - 1e-9).1).abs() < 1e-6);
        }
    }

    #[test]
    fn the_check_refuses_each_bound() {
        let mut trajectory = Trajectory::new();
        for k in 0..5 {
            trajectory.points[k] = TrajectoryPoint {
                x: f64::from(u8::try_from(k).expect("small")),
                velocity: 1.0,
                time_from_start: f64::from(u8::try_from(k).expect("small")),
                ..TrajectoryPoint::default()
            };
        }
        trajectory.len = 5;
        assert_eq!(check(&trajectory, &CONFIG), Ok(()));

        let mut t = trajectory;
        t.len = 1;
        assert_eq!(check(&t, &CONFIG), Err(Bound::Points));
        let mut t = trajectory;
        t.points[3].velocity = 2.0;
        assert_eq!(check(&t, &CONFIG), Err(Bound::Velocity));
        let mut t = trajectory;
        t.points[2].acceleration = -2.5;
        assert_eq!(check(&t, &CONFIG), Err(Bound::Deceleration));
        let mut t = trajectory;
        t.points[2].acceleration = -1.5;
        assert_eq!(check(&t, &CONFIG), Err(Bound::Jerk));
        let mut t = trajectory;
        for p in &mut t.points[..5] {
            p.velocity = 2.0;
        }
        t.points[2].y = 0.5;
        assert_eq!(check(&t, &CONFIG), Err(Bound::LateralAcceleration));
        let mut t = trajectory;
        for p in &mut t.points[..5] {
            p.velocity = 0.2;
        }
        t.points[2].y = 0.3;
        assert_eq!(check(&t, &CONFIG), Err(Bound::SteeringRate));
    }
}
