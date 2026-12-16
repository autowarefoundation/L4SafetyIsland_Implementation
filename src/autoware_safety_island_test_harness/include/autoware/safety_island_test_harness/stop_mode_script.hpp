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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__STOP_MODE_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__STOP_MODE_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_control_msgs/msg/control.hpp>
#include <autoware_planning_msgs/msg/route_state.hpp>
#include <autoware_vehicle_msgs/msg/gear_command.hpp>
#include <autoware_vehicle_msgs/msg/steering_report.hpp>
#include <autoware_vehicle_msgs/msg/velocity_report.hpp>

#include <cstdint>

namespace autoware::safety_island_test_harness
{

// I5 stop_mode_operator alone: scripts I16's vehicle status (I16 is not built
// yet, docs/PLAN-S32Z2.md section 2.1) and the route state, publishes no
// localization input, and checks the stop command and that gear P comes only
// at standstill. Prints one PASS or FAIL line.
class StopModeScript : public rclcpp::Node
{
public:
  explicit StopModeScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t {
    Startup,
    Moving,
    Creeping,
    Standstill,
    RouteSet,
    Arrived,
    MovingAgain,
    StandstillAgain,
    StatusLost,
    Done
  };

  void onTick();
  void onControl(const autoware_control_msgs::msg::Control & msg);
  void onGear(const autoware_vehicle_msgs::msg::GearCommand & msg);

  void publishInputs(const rclcpp::Time & now);
  void enter(Step step, const rclcpp::Time & now);
  void fail(const char * what);

  rclcpp::Publisher<autoware_vehicle_msgs::msg::VelocityReport>::SharedPtr pub_velocity_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::SteeringReport>::SharedPtr pub_steering_;
  rclcpp::Publisher<autoware_planning_msgs::msg::RouteState>::SharedPtr pub_route_state_;
  rclcpp::Subscription<autoware_control_msgs::msg::Control>::SharedPtr sub_control_;
  rclcpp::Subscription<autoware_vehicle_msgs::msg::GearCommand>::SharedPtr sub_gear_;
  rclcpp::TimerBase::SharedPtr timer_;

  double stop_hold_acceleration_;
  bool enable_auto_parking_;

  Step step_{Step::Startup};
  rclcpp::Time step_start_;
  std::uint32_t step_ticks_{0};
  double velocity_{3.0};
  bool publish_velocity_{true};
  std::uint8_t route_state_{autoware_planning_msgs::msg::RouteState::UNSET};

  // The control commands I5 sent since it first held the scripted angle.
  bool steering_seen_{false};
  std::uint32_t controls_{0};
  // The gear commands of the current step: whether P (or not-P) was seen and
  // when the step's first expected gear came.
  std::uint32_t gears_{0};
  bool expected_gear_seen_{false};
  double expected_gear_delay_{0.0};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__STOP_MODE_SCRIPT_HPP_
