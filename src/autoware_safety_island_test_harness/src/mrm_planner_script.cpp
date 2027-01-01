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

#include "autoware/safety_island_test_harness/mrm_planner_script.hpp"

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

using autoware_adapi_v1_msgs::msg::MrmState;
using autoware_planning_msgs::msg::Trajectory;
using autoware_planning_msgs::msg::TrajectoryPoint;
using autoware_safety_island_msgs::msg::IslandMode;
using autoware_vehicle_msgs::msg::GearCommand;
using geometry_msgs::msg::AccelWithCovarianceStamped;
using nav_msgs::msg::Odometry;

namespace
{
constexpr double kTick = 0.02;
// The lane: 200 points at 1 m, straight for 20 m, then a 30 m transition
// into a 150 m radius (0.96 m/s^2 at the cruise speed).
constexpr std::size_t kLanePoints = 200;
constexpr double kStraight = 20.0;
constexpr double kTransition = 30.0;
constexpr double kRadius = 150.0;
constexpr double kCruise = 12.0;
// The bounded stop starts after 1 s; the trajectory of N1 comes at 10 Hz.
constexpr std::uint64_t kActivationTick = 50;
constexpr std::uint64_t kTrajectoryEvery = 5;
constexpr double kSlack = 1.0e-3;
// Generous: 12 m/s stops in 8 s at N7's defaults. A host run measures no
// timing (docs/testing.md); the bound only turns a missing standstill into a
// FAIL instead of a hang.
constexpr std::uint64_t kTimeoutTicks = 1500;

struct LanePoint
{
  double x;
  double y;
  double yaw;
};

LanePoint lane(double s)
{
  LanePoint p{0.0, 0.0, 0.0};
  constexpr double kStep = 0.1;
  for (double d = 0.0; d < s; d += kStep) {
    const double step = std::min(kStep, s - d);
    const double curvature = std::clamp((d - kStraight) / kTransition, 0.0, 1.0) / kRadius;
    p.yaw += curvature * step;
    p.x += std::cos(p.yaw) * step;
    p.y += std::sin(p.yaw) * step;
  }
  return p;
}
}  // namespace

MrmPlannerScript::MrmPlannerScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "mrm_planner_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  deceleration_ = declare_parameter<int>("deceleration_mmps2") * 1.0e-3;

  pub_mode_ = create_publisher<IslandMode>("/si/internal/island_mode", 1);
  pub_trajectory_ = create_publisher<Trajectory>("/si/verified/trajectory", 1);
  pub_kinematic_state_ = create_publisher<Odometry>("/si/ego/kinematic_state", 1);
  pub_acceleration_ = create_publisher<AccelWithCovarianceStamped>("/si/ego/acceleration", 1);
  sub_trajectory_ = create_subscription<Trajectory>(
    "/si/fallback/trajectory", 1, std::bind(&MrmPlannerScript::onTrajectory, this, _1));
  sub_gear_ = create_subscription<GearCommand>(
    "/si/fallback/gear_cmd", 1, std::bind(&MrmPlannerScript::onGear, this, _1));
  sub_state_ = create_subscription<MrmState>(
    "/si/internal/mrm_planner/state", 1, std::bind(&MrmPlannerScript::onState, this, _1));
  timer_ =
    create_wall_timer(std::chrono::milliseconds(20), std::bind(&MrmPlannerScript::onTick, this));

  speed_ = kCruise;
  std::printf("mrm_planner_script: started\n");
}

void MrmPlannerScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  ++ticks_;
  active_ = ticks_ >= kActivationTick;

  IslandMode mode;
  mode.stamp = now;
  mode.mode = active_ ? IslandMode::MODE_MRM_EXECUTE : IslandMode::MODE_ADS_ACTIVE;
  pub_mode_->publish(mode);

  if (ticks_ % kTrajectoryEvery == 1) {
    Trajectory trajectory;
    trajectory.header.stamp = now;
    trajectory.header.frame_id = "map";
    for (std::size_t i = 0; i < kLanePoints; ++i) {
      const LanePoint p = lane(static_cast<double>(i));
      TrajectoryPoint point;
      point.pose.position.x = p.x;
      point.pose.position.y = p.y;
      point.pose.orientation.z = std::sin(0.5 * p.yaw);
      point.pose.orientation.w = std::cos(0.5 * p.yaw);
      point.longitudinal_velocity_mps = static_cast<float>(kCruise);
      trajectory.points.push_back(point);
    }
    pub_trajectory_->publish(trajectory);
  }

  const LanePoint p = lane(s_);
  Odometry odometry;
  odometry.header.stamp = now;
  odometry.header.frame_id = "map";
  odometry.child_frame_id = "base_link";
  odometry.pose.pose.position.x = p.x;
  odometry.pose.pose.position.y = p.y;
  odometry.pose.pose.orientation.z = std::sin(0.5 * p.yaw);
  odometry.pose.pose.orientation.w = std::cos(0.5 * p.yaw);
  odometry.twist.twist.linear.x = speed_;
  pub_kinematic_state_->publish(odometry);

  AccelWithCovarianceStamped acceleration;
  acceleration.header.stamp = now;
  acceleration.header.frame_id = "base_link";
  acceleration.accel.accel.linear.x = acceleration_;
  pub_acceleration_->publish(acceleration);

  s_ += speed_ * kTick;

  if (succeeded_ && parked_) {
    std::printf(
      "mrm_planner_script: standstill after %.2f m, %u trajectories, %u DRIVE commands\n", s_,
      static_cast<unsigned>(trajectories_), static_cast<unsigned>(drives_));
    std::printf("mrm_planner_script: PASS\n");
    finished_ = true;
    return;
  }
  if (ticks_ > kTimeoutTicks) {
    fail("no standstill reached");
  }
}

void MrmPlannerScript::onTrajectory(const Trajectory & msg)
{
  if (finished_) {
    return;
  }
  if (!active_) {
    fail("a trajectory before the bounded stop");
    return;
  }
  if (msg.header.frame_id != "map") {
    fail("the trajectory is not in the map frame");
    return;
  }
  std::size_t n = 0;
  double previous_velocity = 0.0;
  for (const auto & point : msg.points) {
    const double velocity = point.longitudinal_velocity_mps;
    const double acceleration = point.acceleration_mps2;
    if (n > 0 && velocity > previous_velocity + kSlack) {
      fail("the speed rises along the trajectory");
      return;
    }
    if (velocity < -kSlack || acceleration > kSlack || acceleration < -deceleration_ - kSlack) {
      fail("a point outside the ramp's bounds");
      return;
    }
    if (n == 0) {
      speed_ = velocity;
      acceleration_ = acceleration;
    }
    previous_velocity = velocity;
    ++n;
  }
  if (n < 2 || n > 50) {
    fail("the trajectory does not have 2 to 50 points");
    return;
  }
  ++trajectories_;
}

void MrmPlannerScript::onGear(const GearCommand & msg)
{
  if (finished_) {
    return;
  }
  if (!active_) {
    fail("a gear command before the bounded stop");
    return;
  }
  if (msg.command == GearCommand::PARK) {
    if (speed_ > 0.1) {
      fail("PARK while moving");
      return;
    }
    parked_ = true;
  } else if (msg.command == GearCommand::DRIVE) {
    if (parked_) {
      fail("DRIVE after PARK");
      return;
    }
    ++drives_;
  } else {
    fail("a gear other than DRIVE or PARK");
  }
}

void MrmPlannerScript::onState(const MrmState & msg)
{
  if (finished_) {
    return;
  }
  if (msg.state == MrmState::MRM_FAILED) {
    fail("N7 refused the stop");
    return;
  }
  if (!active_ && msg.state != MrmState::NORMAL) {
    fail("not NORMAL before the bounded stop");
    return;
  }
  if (msg.state == MrmState::MRM_SUCCEEDED && !succeeded_) {
    if (speed_ > 0.1) {
      fail("standstill reached while moving");
      return;
    }
    succeeded_ = true;
    std::printf(
      "mrm_planner_script: standstill reached at tick %u\n", static_cast<unsigned>(ticks_));
  }
}

void MrmPlannerScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf("mrm_planner_script: FAIL: %s\n", what);
  finished_ = true;
}

}  // namespace autoware::safety_island_test_harness
