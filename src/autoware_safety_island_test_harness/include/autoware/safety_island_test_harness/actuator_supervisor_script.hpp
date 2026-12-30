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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__ACTUATOR_SUPERVISOR_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__ACTUATOR_SUPERVISOR_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_control_msgs/msg/control.hpp>
#include <autoware_safety_island_msgs/msg/fault_event.hpp>
#include <autoware_vehicle_msgs/msg/actuation_report_stamped.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <autoware_vehicle_msgs/msg/steering_report.hpp>
#include <autoware_vehicle_msgs/msg/velocity_report.hpp>

#include <cstddef>
#include <cstdint>

namespace autoware::safety_island_test_harness
{

// N9 alone (issue #26): plays I1's command (F6) and the vehicle behind I16
// (F5: speed, steering angle, brake report and control mode, 100 Hz) in the
// autonomous mode. The vehicle first tracks a weaving, gently accelerating
// command through first-order actuator lags: no fault. Then the steering
// freezes under a step command: exactly one ACTUATOR_NOT_TRACKING (source 9,
// SEVERITY_BLACKOUT), no earlier than N9's steering response time. Prints
// one PASS or FAIL line.
class ActuatorSupervisorScript : public rclcpp::Node
{
public:
  explicit ActuatorSupervisorScript(rclcpp::NodeHandle handle);

private:
  void onTick();
  void onFault(const autoware_safety_island_msgs::msg::FaultEvent & msg);
  void advance();
  void fail(const char * what);

  rclcpp::Publisher<autoware_control_msgs::msg::Control>::SharedPtr pub_command_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::VelocityReport>::SharedPtr pub_velocity_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::SteeringReport>::SharedPtr pub_steering_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ActuationReportStamped>::SharedPtr pub_actuation_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::FaultEvent>::SharedPtr sub_fault_;
  rclcpp::TimerBase::SharedPtr timer_;

  // N9's own steering response time, from its parameter file.
  double steer_response_time_{0.0};

  std::size_t phase_{0};
  std::uint64_t ticks_{0};
  std::uint32_t phase_ticks_{0};
  double command_steering_{0.0};
  double command_acceleration_{0.0};
  double steering_{0.0};
  double acceleration_{0.0};
  double speed_{0.0};
  rclcpp::Time frozen_at_;
  bool raised_{false};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__ACTUATOR_SUPERVISOR_SCRIPT_HPP_
