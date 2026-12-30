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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SAFE_STOP_PARK_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SAFE_STOP_PARK_SCRIPT_HPP_

#include "autoware/safety_island_test_harness/companion_publisher.hpp"

#include <rclcpp/rclcpp.hpp>

#include <autoware_adapi_v1_msgs/msg/mrm_state.hpp>
#include <autoware_adapi_v1_msgs/msg/operation_mode_state.hpp>
#include <autoware_safety_island_msgs/msg/fault_verdict.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_safety_island_msgs/msg/odd_status.hpp>
#include <autoware_system_msgs/srv/change_operation_mode.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <autoware_vehicle_msgs/msg/gear_command.hpp>
#include <autoware_vehicle_msgs/msg/steering_report.hpp>
#include <autoware_vehicle_msgs/msg/velocity_report.hpp>
#include <autoware_vehicle_msgs/srv/control_mode_command.hpp>
#include <geometry_msgs/msg/accel_with_covariance_stamped.hpp>
#include <nav_msgs/msg/odometry.hpp>
#include <tier4_system_msgs/msg/command_mode_status.hpp>
#include <tier4_system_msgs/msg/mode_change_available.hpp>
#include <tier4_system_msgs/msg/operation_mode_availability.hpp>

#include <cstdint>
#include <optional>
#include <string>

namespace autoware::safety_island_test_harness
{

// B4 from autonomous to gear P with the whole command chain (issue #145):
// N3, I2, I3, I5, I6, I7 and I1 run; the script plays N8's verdict, the HPC
// (its domain, its operation mode request, the mode availability) and the
// vehicle (status, control mode service). It checks that a blackout ends in
// SAFE_STOP with I2 deciding the stop mode, I1 commanding gear P after the
// standstill and I7 reporting the MRM as SUCCEEDED. Prints one PASS or FAIL
// line.
class SafeStopParkScript : public rclcpp::Node
{
public:
  explicit SafeStopParkScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t { Startup, Engage, Autonomous, Blackout, Stopped, Done };

  void onTick();
  void onIslandMode(const autoware_safety_island_msgs::msg::IslandMode & msg);
  void onCommandModeStatus(const tier4_system_msgs::msg::CommandModeStatus & msg);
  void onGear(const autoware_vehicle_msgs::msg::GearCommand & msg);
  void onMrmState(const autoware_adapi_v1_msgs::msg::MrmState & msg);
  void onControlModeRequest(
    const autoware_vehicle_msgs::srv::ControlModeCommand::Request & request,
    autoware_vehicle_msgs::srv::ControlModeCommand::Response & response);

  void publishInputs(const rclcpp::Time & now);
  void enter(Step step, const rclcpp::Time & now);
  void fail(const char * what);

  rclcpp::Publisher<autoware_safety_island_msgs::msg::FaultVerdict>::SharedPtr pub_verdict_;
  CompanionPublisher<autoware_safety_island_msgs::msg::OddStatus> pub_odd_status_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::VelocityReport>::SharedPtr pub_velocity_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::SteeringReport>::SharedPtr pub_steering_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  rclcpp::Publisher<nav_msgs::msg::Odometry>::SharedPtr pub_kinematic_state_;
  rclcpp::Publisher<geometry_msgs::msg::AccelWithCovarianceStamped>::SharedPtr pub_acceleration_;
  rclcpp::Publisher<tier4_system_msgs::msg::OperationModeAvailability>::SharedPtr pub_availability_;
  CompanionPublisher<autoware_adapi_v1_msgs::msg::OperationModeState> pub_operation_mode_state_;
  rclcpp::Publisher<tier4_system_msgs::msg::ModeChangeAvailable>::SharedPtr
    pub_transition_available_;
  rclcpp::Publisher<tier4_system_msgs::msg::ModeChangeAvailable>::SharedPtr
    pub_transition_completed_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr sub_island_mode_;
  rclcpp::Subscription<tier4_system_msgs::msg::CommandModeStatus>::SharedPtr sub_command_mode_;
  rclcpp::Subscription<autoware_vehicle_msgs::msg::GearCommand>::SharedPtr sub_gear_;
  rclcpp::Subscription<autoware_adapi_v1_msgs::msg::MrmState>::SharedPtr sub_mrm_state_;
  rclcpp::Service<autoware_vehicle_msgs::srv::ControlModeCommand>::SharedPtr srv_control_mode_;
  rclcpp::Owned<rclcpp::PollClient<autoware_system_msgs::srv::ChangeOperationMode>>
    client_operation_mode_;
  std::optional<
    rclcpp::PollClient<autoware_system_msgs::srv::ChangeOperationMode>::FutureAndRequestId>
    pending_change_;
  rclcpp::TimerBase::SharedPtr timer_;

  Step step_{Step::Startup};
  rclcpp::Time step_start_;
  std::uint32_t step_ticks_{0};
  double velocity_{0.0};
  bool engaged_{false};
  std::uint8_t severity_{autoware_safety_island_msgs::msg::FaultVerdict::SEVERITY_NONE};
  std::uint32_t fault_code_{0};
  bool change_sent_{false};

  std::uint8_t mode_{autoware_safety_island_msgs::msg::IslandMode::MODE_BOOT};
  std::optional<std::uint16_t> decided_;
  // I3's statuses and its last one (mode:requested/selected), for a FAIL line.
  std::uint32_t statuses_{0};
  std::string last_status_;
  std::uint32_t gears_{0};
  std::uint8_t mrm_state_{autoware_adapi_v1_msgs::msg::MrmState::UNKNOWN};
  // The decided mode has held since this tick.
  std::uint32_t decided_since_{0};
  // Stopped: when SAFE_STOP and gear P were first seen.
  std::optional<rclcpp::Time> safe_stop_at_;
  std::optional<double> park_delay_;
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SAFE_STOP_PARK_SCRIPT_HPP_
