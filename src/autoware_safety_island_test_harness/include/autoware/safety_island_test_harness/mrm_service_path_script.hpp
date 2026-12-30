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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_SERVICE_PATH_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_SERVICE_PATH_SCRIPT_HPP_

#include "autoware/safety_island_test_harness/companion_publisher.hpp"

#include <rclcpp/rclcpp.hpp>

#include <autoware_adapi_v1_msgs/msg/mrm_state.hpp>
#include <autoware_adapi_v1_msgs/msg/operation_mode_state.hpp>
#include <autoware_control_msgs/msg/control.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <nav_msgs/msg/odometry.hpp>
#include <tier4_system_msgs/msg/mrm_behavior_status.hpp>
#include <tier4_system_msgs/msg/operation_mode_availability.hpp>

#include <cstdint>
#include <vector>

namespace autoware::safety_island_test_harness
{

// The OperateMrm path from I7 to I6 end to end (design V1.0 section 9.3, the
// phase-1 exit criterion), then I6's braking command (B4): scripts the inputs
// of I7 and the command I1 last sent (a feedback edge, docs/PLAN-S32Z2.md
// section 2.1), requests the emergency stop through N3's mode and checks the
// deceleration profile and that the steering never moves away from the angle
// it started at. Prints one PASS or FAIL line.
class MrmServicePathScript : public rclcpp::Node
{
public:
  explicit MrmServicePathScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t { Nominal, Requested, Braking, Done };

  struct Sample
  {
    double t;
    double velocity;
    double acceleration;
    double jerk;
    double steering;
  };

  void onTick();
  void onMrmState(const autoware_adapi_v1_msgs::msg::MrmState & msg);
  void onStatus(const tier4_system_msgs::msg::MrmBehaviorStatus & msg);
  void onEmergencyControl(const autoware_control_msgs::msg::Control & msg);

  void publishInputs(const rclcpp::Time & now);
  bool checkProfile();
  void fail(const char * what);

  rclcpp::Publisher<tier4_system_msgs::msg::OperationModeAvailability>::SharedPtr pub_availability_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr pub_island_mode_;
  rclcpp::Publisher<nav_msgs::msg::Odometry>::SharedPtr pub_odometry_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  CompanionPublisher<autoware_adapi_v1_msgs::msg::OperationModeState> pub_operation_mode_state_;
  rclcpp::Publisher<autoware_control_msgs::msg::Control>::SharedPtr pub_vehicle_control_;
  rclcpp::Subscription<autoware_adapi_v1_msgs::msg::MrmState>::SharedPtr sub_mrm_state_;
  rclcpp::Subscription<tier4_system_msgs::msg::MrmBehaviorStatus>::SharedPtr sub_status_;
  rclcpp::Subscription<autoware_control_msgs::msg::Control>::SharedPtr sub_emergency_control_;
  rclcpp::TimerBase::SharedPtr timer_;

  double target_acceleration_;
  double target_jerk_;
  double steering_relaxation_rate_;

  Step step_{Step::Nominal};
  rclcpp::Time step_start_;
  std::uint8_t island_mode_{autoware_safety_island_msgs::msg::IslandMode::MODE_ADS_ACTIVE};
  bool have_mrm_state_{false};
  autoware_adapi_v1_msgs::msg::MrmState mrm_state_{};
  bool have_status_{false};
  std::uint8_t status_{tier4_system_msgs::msg::MrmBehaviorStatus::NOT_AVAILABLE};
  std::vector<Sample> samples_;
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_SERVICE_PATH_SCRIPT_HPP_
