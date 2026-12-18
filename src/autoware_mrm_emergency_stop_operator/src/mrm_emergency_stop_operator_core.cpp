// Copyright 2022 Tier IV, Inc.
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

#include "mrm_emergency_stop_operator_core.hpp"

#include <algorithm>
#include <cstdint>
#include <memory>
#include <utility>

namespace autoware::mrm_emergency_stop_operator
{

// Application trace markers (docs/testing/integration.md, Island trace).
constexpr uint32_t kTraceControlEgress = 1;
constexpr uint32_t kTraceSourceI6 = 6;

MrmEmergencyStopOperator::MrmEmergencyStopOperator(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "mrm_emergency_stop_operator")
{
  // Parameter
  params_.update_rate = declare_parameter<int>("update_rate");
  params_.target_acceleration = declare_parameter<double>("target_acceleration");
  params_.target_jerk = declare_parameter<double>("target_jerk");
  params_.steering_relaxation_rate = declare_parameter<double>("steering_relaxation_rate");

  // Subscriber
  sub_control_cmd_ = create_subscription<Control>(
    "~/input/control/control_cmd", 1,
    std::bind(&MrmEmergencyStopOperator::onControlCommand, this, std::placeholders::_1));

  // Server
  service_operation_ = create_service<OperateMrm>(
    "~/input/mrm/emergency_stop/operate", std::bind(
                                            &MrmEmergencyStopOperator::operateEmergencyStop, this,
                                            std::placeholders::_1, std::placeholders::_2));

  // Publisher
  pub_status_ = create_publisher<MrmBehaviorStatus>("~/output/mrm/emergency_stop/status", 1);
  pub_control_cmd_ = create_publisher<Control>("~/output/mrm/emergency_stop/control_cmd", 1);

  // Timer
  const auto update_period_ns = rclcpp::Rate(params_.update_rate).period();
  timer_ = rclcpp::create_timer(
    this, get_clock(), update_period_ns, std::bind(&MrmEmergencyStopOperator::onTimer, this));

  // Initialize
  status_.state = MrmBehaviorStatus::AVAILABLE;
  is_prev_control_cmd_subscribed_ = false;
}

void MrmEmergencyStopOperator::onControlCommand(const Control & msg)
{
  if (status_.state != MrmBehaviorStatus::OPERATING) {
    prev_control_cmd_ = msg;
    is_prev_control_cmd_subscribed_ = true;
  }
}

void MrmEmergencyStopOperator::operateEmergencyStop(
  const OperateMrm::Request::SharedPtr request, OperateMrm::Response::SharedPtr response)
{
  if (request->operate == true) {
    const bool was_operating = (status_.state == MrmBehaviorStatus::OPERATING);
    status_.state = MrmBehaviorStatus::OPERATING;
    response->response.success = true;
    // Island: the first braking command goes out with the request, not at
    // the next tick (the on_operate path of the node contract).
    if (!was_operating) {
      onTimer();
    }
  } else {
    status_.state = MrmBehaviorStatus::AVAILABLE;
    response->response.success = true;
  }
}

void MrmEmergencyStopOperator::publishStatus() const
{
  auto status = std::make_unique<MrmBehaviorStatus>();
  *status = status_;
  status->stamp = this->now();
  pub_status_->publish(std::move(status));
}

void MrmEmergencyStopOperator::publishControlCommand(const Control & command) const
{
  auto control_cmd = std::make_unique<Control>();
  *control_cmd = command;
  pub_control_cmd_->publish(std::move(control_cmd));
  rclcpp::trace_marker(kTraceControlEgress, kTraceSourceI6);
}

void MrmEmergencyStopOperator::onTimer()
{
  if (status_.state == MrmBehaviorStatus::OPERATING) {
    auto control_cmd = calcTargetAcceleration(prev_control_cmd_);
    publishControlCommand(control_cmd);
    prev_control_cmd_ = control_cmd;
  } else {
    publishControlCommand(prev_control_cmd_);
  }
  publishStatus();
}

Control MrmEmergencyStopOperator::calcTargetAcceleration(const Control & prev_control_cmd) const
{
  auto control_cmd = Control();

  if (!is_prev_control_cmd_subscribed_) {
    control_cmd.stamp = this->now();
    control_cmd.longitudinal.stamp = this->now();
    control_cmd.longitudinal.velocity = 0.0;
    control_cmd.longitudinal.acceleration = static_cast<float>(params_.target_acceleration);
    control_cmd.longitudinal.jerk = 0.0;
    control_cmd.lateral.stamp = this->now();
    control_cmd.lateral.steering_tire_angle = 0.0;
    control_cmd.lateral.steering_tire_rotation_rate = 0.0;
    return control_cmd;
  }

  control_cmd = prev_control_cmd;
  const auto dt = (this->now() - prev_control_cmd.stamp).seconds();

  control_cmd.stamp = this->now();
  control_cmd.longitudinal.stamp = this->now();
  control_cmd.longitudinal.velocity = static_cast<float>(std::max(
    prev_control_cmd.longitudinal.velocity + prev_control_cmd.longitudinal.acceleration * dt, 0.0));
  control_cmd.longitudinal.acceleration = static_cast<float>(std::max(
    prev_control_cmd.longitudinal.acceleration + params_.target_jerk * dt,
    params_.target_acceleration));
  if (prev_control_cmd.longitudinal.acceleration == params_.target_acceleration) {
    control_cmd.longitudinal.jerk = 0.0;
  } else {
    control_cmd.longitudinal.jerk = static_cast<float>(params_.target_jerk);
  }
  relaxSteering(control_cmd, dt);

  return control_cmd;
}

// Island (B4, design V1.0 section 3.1): the island does not steer. The angle
// is held and relaxes toward straight at steering_relaxation_rate, never past
// it, so the command never moves away from the angle it started at.
void MrmEmergencyStopOperator::relaxSteering(Control & control_cmd, const double dt) const
{
  const double angle = control_cmd.lateral.steering_tire_angle;
  const double step = std::max(params_.steering_relaxation_rate, 0.0) * std::max(dt, 0.0);
  double relaxed = 0.0;
  if (angle > step) {
    relaxed = angle - step;
  } else if (angle < -step) {
    relaxed = angle + step;
  }
  double rate = 0.0;
  if (relaxed != angle) {
    rate = (angle > 0.0) ? -params_.steering_relaxation_rate : params_.steering_relaxation_rate;
  }
  control_cmd.lateral.stamp = control_cmd.stamp;
  control_cmd.lateral.steering_tire_angle = static_cast<float>(relaxed);
  control_cmd.lateral.steering_tire_rotation_rate = static_cast<float>(rate);
}

}  // namespace autoware::mrm_emergency_stop_operator
