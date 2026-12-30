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

#include "autoware/safety_island_test_harness/actuator_supervisor_script.hpp"

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

using autoware_control_msgs::msg::Control;
using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_vehicle_msgs::msg::ActuationReportStamped;
using autoware_vehicle_msgs::msg::ControlModeReport;
using autoware_vehicle_msgs::msg::SteeringReport;
using autoware_vehicle_msgs::msg::VelocityReport;

namespace
{
// A stamp further than this from the script's clock is not ROS time
// (a monotonic clock since boot reads years off).
constexpr double kStampSlack = 1.0;
constexpr double kTick = 0.01;
constexpr double kPi = 3.14159265358979323846;
// The tracked command: a 0.1 rad weave at 0.25 Hz and a 0.4 m/s^2 swell at
// 0.1 Hz, well inside N9's tolerances once the lags settle.
constexpr double kWeaveAmplitude = 0.1;
constexpr double kWeaveHz = 0.25;
constexpr double kSwellAmplitude = 0.4;
constexpr double kSwellHz = 0.1;
// The vehicle's actuator lags.
constexpr double kSteeringLag = 0.1;
constexpr double kAccelerationLag = 0.25;
constexpr double kStartSpeed = 5.0;
// The steering step the frozen actuator does not follow.
constexpr double kStepSteering = 0.2;
constexpr std::uint32_t kTrackingTicks = 500;
// Ticks after the fault in which a second one would fail the run.
constexpr std::uint32_t kQuietTicks = 100;
// Generous: a host run measures no timing (docs/testing.md); the bound only
// turns a missing reaction into a FAIL instead of a hang.
constexpr double kReactionTimeout = 5.0;

enum Phase : std::size_t { kTracking, kFrozen, kAfter };
}  // namespace

ActuatorSupervisorScript::ActuatorSupervisorScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "actuator_supervisor_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  steer_response_time_ = declare_parameter<int>("steer_response_time_ms") * 1.0e-3;

  pub_command_ = create_publisher<Control>("/si/command/control_cmd", 1);
  pub_velocity_ = create_publisher<VelocityReport>("/vehicle/status/velocity_status", 1);
  pub_steering_ = create_publisher<SteeringReport>("/vehicle/status/steering_status", 1);
  pub_actuation_ = create_publisher<ActuationReportStamped>("/vehicle/status/actuation_status", 1);
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);
  sub_fault_ = create_subscription<FaultEvent>(
    "/si/internal/fault_event", 1, std::bind(&ActuatorSupervisorScript::onFault, this, _1));
  timer_ = create_wall_timer(
    std::chrono::milliseconds(10), std::bind(&ActuatorSupervisorScript::onTick, this));

  speed_ = kStartSpeed;
  std::printf("actuator_supervisor_script: started\n");
}

void ActuatorSupervisorScript::advance()
{
  const double t = static_cast<double>(ticks_) * kTick;
  if (phase_ == kTracking) {
    command_steering_ = kWeaveAmplitude * std::sin(2.0 * kPi * kWeaveHz * t);
    command_acceleration_ = kSwellAmplitude * std::sin(2.0 * kPi * kSwellHz * t);
    steering_ += (command_steering_ - steering_) * kTick / kSteeringLag;
  } else {
    command_steering_ = kStepSteering;
  }
  acceleration_ += (command_acceleration_ - acceleration_) * kTick / kAccelerationLag;
  speed_ = std::max(0.0, speed_ + acceleration_ * kTick);
}

void ActuatorSupervisorScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  ++ticks_;
  ++phase_ticks_;
  advance();

  Control command;
  command.stamp = now;
  command.lateral.stamp = now;
  command.lateral.steering_tire_angle = static_cast<float>(command_steering_);
  command.longitudinal.stamp = now;
  command.longitudinal.velocity = static_cast<float>(speed_);
  command.longitudinal.acceleration = static_cast<float>(command_acceleration_);
  command.longitudinal.is_defined_acceleration = true;
  pub_command_->publish(command);

  VelocityReport velocity;
  velocity.header.stamp = now;
  velocity.header.frame_id = "base_link";
  velocity.longitudinal_velocity = static_cast<float>(speed_);
  pub_velocity_->publish(velocity);

  SteeringReport steering;
  steering.stamp = now;
  steering.steering_tire_angle = static_cast<float>(steering_);
  pub_steering_->publish(steering);

  ActuationReportStamped actuation;
  actuation.header.stamp = now;
  actuation.actuation_report.accel_report = std::max(0.0, acceleration_);
  actuation.actuation_report.brake_report = std::max(0.0, -acceleration_);
  pub_actuation_->publish(actuation);

  ControlModeReport mode;
  mode.stamp = now;
  mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(mode);

  switch (phase_) {
    case kTracking:
      if (phase_ticks_ >= kTrackingTicks) {
        std::printf(
          "actuator_supervisor_script: normal tracking: no fault in %u tick(s)\n",
          static_cast<unsigned>(phase_ticks_));
        phase_ = kFrozen;
        phase_ticks_ = 0;
        frozen_at_ = now;
      }
      break;
    case kFrozen:
      if ((now - frozen_at_).seconds() > kReactionTimeout) {
        fail("no fault from N9 with the steering frozen");
      }
      break;
    case kAfter:
      if (phase_ticks_ >= kQuietTicks) {
        std::printf("actuator_supervisor_script: PASS\n");
        finished_ = true;
      }
      break;
    default:
      break;
  }
}

void ActuatorSupervisorScript::onFault(const FaultEvent & msg)
{
  if (finished_ || msg.source != 9) {
    return;
  }
  const rclcpp::Time now = this->now();
  if (std::abs((now - rclcpp::Time(msg.stamp)).seconds()) > kStampSlack) {
    fail("N9's FaultEvent's stamp is not ROS time");
    return;
  }
  if (phase_ == kTracking) {
    fail("a fault from N9 during normal tracking");
    return;
  }
  if (raised_) {
    fail("ACTUATOR_NOT_TRACKING raised twice");
    return;
  }
  if (
    msg.code != FaultEvent::CODE_ACTUATOR_NOT_TRACKING ||
    msg.severity != FaultEvent::SEVERITY_BLACKOUT) {
    fail("N9's fault is not ACTUATOR_NOT_TRACKING at BLACKOUT");
    return;
  }
  const double after = (now - frozen_at_).seconds();
  if (after < steer_response_time_) {
    fail("ACTUATOR_NOT_TRACKING before N9's steering response time");
    return;
  }
  raised_ = true;
  phase_ = kAfter;
  phase_ticks_ = 0;
  std::printf(
    "actuator_supervisor_script: ACTUATOR_NOT_TRACKING %.3f s after the steering froze\n", after);
}

void ActuatorSupervisorScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf(
    "actuator_supervisor_script: FAIL in phase %u: %s\n", static_cast<unsigned>(phase_), what);
  finished_ = true;
}

}  // namespace autoware::safety_island_test_harness
