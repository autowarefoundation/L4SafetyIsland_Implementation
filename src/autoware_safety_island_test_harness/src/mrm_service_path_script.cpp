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

#include "autoware/safety_island_test_harness/mrm_service_path_script.hpp"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

namespace
{
// The Data IDs of the HPC interfaces the script publishes, as the bringup's
// launch/interfaces.contract.yaml states them.
constexpr std::uint16_t kOperationModeStateDataId = 0x0105;

// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kStartupTimeout = 10.0;
constexpr double kReactionTimeout = 1.0;
constexpr double kSettle = 0.2;
// The command I1 last sent to the vehicle, which I6 starts from.
constexpr double kVelocity = 5.0;
constexpr double kSteering = 0.2;
// Float32 on the wire.
constexpr double kEps = 1e-4;
}  // namespace

using autoware_adapi_v1_msgs::msg::MrmState;
using autoware_adapi_v1_msgs::msg::OperationModeState;
using autoware_control_msgs::msg::Control;
using autoware_safety_island_msgs::msg::IslandMode;
using autoware_vehicle_msgs::msg::ControlModeReport;
using tier4_system_msgs::msg::MrmBehaviorStatus;
using tier4_system_msgs::msg::OperationModeAvailability;

MrmServicePathScript::MrmServicePathScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "mrm_service_path_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  // I6's own values, from its parameter file (the test launch file passes it).
  declare_parameter<int>("update_rate");
  target_acceleration_ = declare_parameter<double>("target_acceleration");
  target_jerk_ = declare_parameter<double>("target_jerk");
  steering_relaxation_rate_ = declare_parameter<double>("steering_relaxation_rate");

  pub_availability_ =
    create_publisher<OperationModeAvailability>("/system/operation_mode/availability", 1);
  pub_island_mode_ = create_publisher<IslandMode>("/si/internal/island_mode", 1);
  pub_odometry_ = create_publisher<nav_msgs::msg::Odometry>("/si/ego/kinematic_state", 1);
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);
  pub_operation_mode_state_ = CompanionPublisher<OperationModeState>(
    *this, "/api/operation_mode/state", kOperationModeStateDataId);
  pub_vehicle_control_ = create_publisher<Control>("/si/command/control_cmd", 1);
  sub_mrm_state_ = create_subscription<MrmState>(
    "/system/fail_safe/mrm_state", 1, std::bind(&MrmServicePathScript::onMrmState, this, _1));
  sub_status_ = create_subscription<MrmBehaviorStatus>(
    "/system/mrm/emergency_stop/status", 1, std::bind(&MrmServicePathScript::onStatus, this, _1));
  sub_emergency_control_ = create_subscription<Control>(
    "/system/emergency/control_cmd", 10,
    std::bind(&MrmServicePathScript::onEmergencyControl, this, _1));
  timer_ = create_wall_timer(
    std::chrono::milliseconds(10), std::bind(&MrmServicePathScript::onTick, this));

  samples_.reserve(512);
  step_start_ = now();
  std::printf(
    "mrm_service_path_script: started (a_emg %.2f m/s^2, jerk %.2f m/s^3, steering relaxation "
    "%.3f rad/s)\n",
    target_acceleration_, target_jerk_, steering_relaxation_rate_);
}

void MrmServicePathScript::onMrmState(const MrmState & msg)
{
  mrm_state_ = msg;
  have_mrm_state_ = true;
}

void MrmServicePathScript::onStatus(const MrmBehaviorStatus & msg)
{
  status_ = msg.state;
  have_status_ = true;
}

void MrmServicePathScript::onEmergencyControl(const Control & msg)
{
  if (step_ == Step::Nominal || finished_) {
    return;
  }
  const bool computed = msg.longitudinal.acceleration != 0.0F || msg.longitudinal.jerk != 0.0F;
  if (samples_.empty() && !computed) {
    return;
  }
  samples_.push_back(
    Sample{
      rclcpp::Time(msg.stamp).seconds(), msg.longitudinal.velocity, msg.longitudinal.acceleration,
      msg.longitudinal.jerk, msg.lateral.steering_tire_angle});
}

void MrmServicePathScript::publishInputs(const rclcpp::Time & now)
{
  OperationModeAvailability availability;
  availability.stamp = now;
  availability.stop = true;
  availability.autonomous = true;
  availability.local = true;
  availability.remote = true;
  availability.emergency_stop = true;
  pub_availability_->publish(availability);

  IslandMode island_mode;
  island_mode.stamp = now;
  island_mode.mode = island_mode_;
  pub_island_mode_->publish(island_mode);

  nav_msgs::msg::Odometry odometry;
  odometry.header.stamp = now;
  odometry.twist.twist.linear.x = kVelocity;
  pub_odometry_->publish(odometry);

  ControlModeReport control_mode;
  control_mode.stamp = now;
  control_mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(control_mode);

  OperationModeState operation_mode;
  operation_mode.stamp = now;
  operation_mode.mode = OperationModeState::AUTONOMOUS;
  operation_mode.is_autoware_control_enabled = true;
  operation_mode.is_autonomous_mode_available = true;
  pub_operation_mode_state_.publish(operation_mode);

  Control control;
  control.stamp = now;
  control.longitudinal.stamp = now;
  control.longitudinal.velocity = kVelocity;
  control.longitudinal.acceleration = 0.0F;
  control.longitudinal.jerk = 0.0F;
  control.lateral.stamp = now;
  control.lateral.steering_tire_angle = kSteering;
  pub_vehicle_control_->publish(control);
}

// The command stream I6 sent from the request on. The deceleration profile:
// the acceleration falls from the vehicle's at the target jerk, never below
// a_emg, and holds a_emg; the velocity follows it to zero. The steering (B4
// does not steer): it starts at the vehicle's angle and only ever moves
// toward straight, by at most the relaxation rate.
bool MrmServicePathScript::checkProfile()
{
  if (samples_.size() < 2) {
    fail("too few emergency commands");
    return false;
  }
  const Sample & first = samples_.front();
  if (std::fabs(first.steering) > kSteering + kEps || first.steering * kSteering < 0.0) {
    fail("the first command steers away from the vehicle's angle");
    return false;
  }
  for (std::size_t k = 1; k < samples_.size(); ++k) {
    const Sample & a = samples_[k - 1];
    const Sample & b = samples_[k];
    const double dt = b.t - a.t;
    if (dt <= 0.0) {
      fail("emergency commands out of order");
      return false;
    }
    if (b.acceleration > a.acceleration + kEps) {
      fail("the deceleration eased off");
      return false;
    }
    if (b.acceleration < target_acceleration_ - kEps) {
      fail("the deceleration exceeds a_emg");
      return false;
    }
    if (b.acceleration < a.acceleration + target_jerk_ * dt - 1e-3) {
      fail("the deceleration grew faster than the target jerk");
      return false;
    }
    const double expected_velocity = std::max(a.velocity + a.acceleration * dt, 0.0);
    if (std::fabs(b.velocity - expected_velocity) > 1e-3 || b.velocity < 0.0) {
      fail("the velocity does not follow the deceleration");
      return false;
    }
    if (std::fabs(b.steering) > std::fabs(a.steering) + kEps) {
      fail("the steering moved away from straight");
      return false;
    }
    if (a.steering * b.steering < 0.0) {
      fail("the steering crossed straight");
      return false;
    }
    if (std::fabs(a.steering) - std::fabs(b.steering) > steering_relaxation_rate_ * dt + kEps) {
      fail("the steering relaxed faster than its rate");
      return false;
    }
  }
  const Sample & last = samples_.back();
  if (std::fabs(last.acceleration - target_acceleration_) > kEps || last.jerk != 0.0) {
    fail("the deceleration never reached a_emg");
    return false;
  }
  if (std::fabs(last.steering) >= std::fabs(first.steering) && first.steering != 0.0) {
    fail("the steering never relaxed");
    return false;
  }
  std::printf(
    "mrm_service_path_script: %zu commands over %.2f s: acceleration %.3f -> %.3f m/s^2, "
    "velocity %.3f -> %.3f m/s, steering %.4f -> %.4f rad\n",
    samples_.size(), last.t - first.t, first.acceleration, last.acceleration, first.velocity,
    last.velocity, first.steering, last.steering);
  return true;
}

void MrmServicePathScript::fail(const char * what)
{
  std::printf(
    "mrm_service_path_script: FAIL at step %u: %s (status %u, mrm_state %u/%u, %zu commands)\n",
    static_cast<unsigned>(step_), what, static_cast<unsigned>(status_),
    static_cast<unsigned>(mrm_state_.state), static_cast<unsigned>(mrm_state_.behavior),
    samples_.size());
  finished_ = true;
}

void MrmServicePathScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  const double elapsed = (now - step_start_).seconds();
  publishInputs(now);

  switch (step_) {
    case Step::Nominal:
      if (
        have_mrm_state_ && mrm_state_.state == MrmState::NORMAL && have_status_ &&
        status_ == MrmBehaviorStatus::AVAILABLE && elapsed > kSettle) {
        island_mode_ = IslandMode::MODE_EMERGENCY_STOP;
        step_ = Step::Requested;
        step_start_ = now;
      } else if (elapsed > kStartupTimeout) {
        fail("I7 and I6 never reported NORMAL and AVAILABLE");
      }
      return;

    case Step::Requested:
      if (
        status_ == MrmBehaviorStatus::OPERATING && mrm_state_.state == MrmState::MRM_OPERATING &&
        mrm_state_.behavior == MrmState::EMERGENCY_STOP && !samples_.empty()) {
        std::printf(
          "mrm_service_path_script: I6 operating %.0f ms after the request\n", elapsed * 1000.0);
        step_ = Step::Braking;
        step_start_ = now;
      } else if (elapsed > kReactionTimeout) {
        fail("I6 is not operating after N3 requested the emergency stop");
      }
      return;

    case Step::Braking: {
      const double ramp = target_acceleration_ / target_jerk_;
      if (elapsed > ramp + 0.5) {
        step_ = Step::Done;
        if (checkProfile()) {
          std::printf("mrm_service_path_script: PASS\n");
        }
        finished_ = true;
      }
      return;
    }

    case Step::Done:
      return;
  }
}

}  // namespace autoware::safety_island_test_harness
