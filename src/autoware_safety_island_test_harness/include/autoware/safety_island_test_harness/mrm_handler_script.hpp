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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_HANDLER_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_HANDLER_SCRIPT_HPP_

#include "autoware/safety_island_test_harness/companion_publisher.hpp"

#include <rclcpp/rclcpp.hpp>

#include <autoware_adapi_v1_msgs/msg/mrm_state.hpp>
#include <autoware_adapi_v1_msgs/msg/operation_mode_state.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <autoware_vehicle_msgs/msg/hazard_lights_command.hpp>
#include <nav_msgs/msg/odometry.hpp>
#include <tier4_system_msgs/msg/mrm_behavior_status.hpp>
#include <tier4_system_msgs/msg/operation_mode_availability.hpp>
#include <tier4_system_msgs/srv/operate_mrm.hpp>

#include <cstdint>

namespace autoware::safety_island_test_harness
{

// Scripts the inputs of I7 mrm_handler and stubs I6's OperateMrm server and
// status (a feedback edge, docs/PLAN-S32Z2.md section 2.1), then checks that
// each fault reaches I6 as an OperateMrm call, that SAFE_STOP ends the MRM
// without one and that a new EMERGENCY_STOP operates I6 again. Prints one
// PASS or FAIL line.
class MrmHandlerScript : public rclcpp::Node
{
public:
  explicit MrmHandlerScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t {
    Nominal,
    Unavailable,
    Recovered,
    Silent,
    Resumed,
    IslandEmergencyStop,
    SafeStop,
    NewEmergencyStop,
    Done,
  };

  void onTick();
  void onMrmState(const autoware_adapi_v1_msgs::msg::MrmState & msg);
  void onHazard(const autoware_vehicle_msgs::msg::HazardLightsCommand & msg);
  void onOperate(
    const tier4_system_msgs::srv::OperateMrm::Request & request,
    tier4_system_msgs::srv::OperateMrm::Response & response);

  void publishAvailability();
  void publishInputs(const rclcpp::Time & now);
  bool expectOperated(bool operate, std::uint16_t state, std::uint16_t behavior) const;
  void advance(Step next, const rclcpp::Time & now);
  void fail(const char * what);

  rclcpp::Publisher<tier4_system_msgs::msg::OperationModeAvailability>::SharedPtr pub_availability_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr pub_island_mode_;
  rclcpp::Publisher<nav_msgs::msg::Odometry>::SharedPtr pub_odometry_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  CompanionPublisher<autoware_adapi_v1_msgs::msg::OperationModeState> pub_operation_mode_state_;
  rclcpp::Publisher<tier4_system_msgs::msg::MrmBehaviorStatus>::SharedPtr pub_emergency_status_;
  rclcpp::Subscription<autoware_adapi_v1_msgs::msg::MrmState>::SharedPtr sub_mrm_state_;
  rclcpp::Subscription<autoware_vehicle_msgs::msg::HazardLightsCommand>::SharedPtr sub_hazard_;
  rclcpp::Service<tier4_system_msgs::srv::OperateMrm>::SharedPtr srv_operate_;
  rclcpp::TimerBase::SharedPtr timer_;
  rclcpp::TimerBase::SharedPtr timer_availability_;

  Step step_{Step::Nominal};
  rclcpp::Time step_start_;
  bool autonomous_available_{true};
  bool availability_silent_{false};
  std::uint8_t island_mode_{autoware_safety_island_msgs::msg::IslandMode::MODE_ADS_ACTIVE};
  bool operating_{false};
  std::uint32_t input_ticks_{0};
  bool have_operate_{false};
  bool last_operate_{false};
  std::uint32_t operate_calls_{0};
  std::uint32_t operate_calls_before_{0};
  bool stopped_{false};
  bool have_mrm_state_{false};
  autoware_adapi_v1_msgs::msg::MrmState mrm_state_{};
  std::uint8_t hazard_{autoware_vehicle_msgs::msg::HazardLightsCommand::NO_COMMAND};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_HANDLER_SCRIPT_HPP_
