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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__ROUTE_STATE_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__ROUTE_STATE_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_planning_msgs/msg/route_state.hpp>
#include <autoware_safety_island_msgs/msg/fault_verdict.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_vehicle_msgs/msg/gear_command.hpp>
#include <autoware_vehicle_msgs/msg/steering_report.hpp>
#include <autoware_vehicle_msgs/msg/velocity_report.hpp>

#include <cstdint>

namespace autoware::safety_island_test_harness
{

// N3 si_state_machine and I5 stop_mode_operator together: scripts N8's
// verdict and I16's vehicle status, and checks that N3's route state lets I5
// park in SAFE_STOP only. Prints one PASS or FAIL line.
class RouteStateScript : public rclcpp::Node
{
public:
  explicit RouteStateScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t { Startup, Standby, Braking, Stopped, NewBlackout, Done };

  void onTick();
  void onIslandMode(const autoware_safety_island_msgs::msg::IslandMode & msg);
  void onRouteState(const autoware_planning_msgs::msg::RouteState & msg);
  void onGear(const autoware_vehicle_msgs::msg::GearCommand & msg);

  void publishInputs(const rclcpp::Time & now);
  void enter(Step step, const rclcpp::Time & now);
  void fail(const char * what);

  rclcpp::Publisher<autoware_safety_island_msgs::msg::FaultVerdict>::SharedPtr pub_verdict_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::VelocityReport>::SharedPtr pub_velocity_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::SteeringReport>::SharedPtr pub_steering_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr sub_island_mode_;
  rclcpp::Subscription<autoware_planning_msgs::msg::RouteState>::SharedPtr sub_route_state_;
  rclcpp::Subscription<autoware_vehicle_msgs::msg::GearCommand>::SharedPtr sub_gear_;
  rclcpp::TimerBase::SharedPtr timer_;

  bool enable_auto_parking_;

  Step step_{Step::Startup};
  rclcpp::Time step_start_;
  std::uint32_t step_ticks_{0};
  double velocity_{0.0};
  std::uint8_t severity_{autoware_safety_island_msgs::msg::FaultVerdict::SEVERITY_NONE};
  std::uint32_t fault_code_{0};

  std::uint8_t mode_{autoware_safety_island_msgs::msg::IslandMode::MODE_BOOT};
  // The messages of the current step.
  std::uint32_t route_states_{0};
  std::uint32_t gears_{0};
  // The step's mode and route state seen (Braking, Stopped, NewBlackout).
  bool mode_reached_{false};
  bool route_state_reached_{false};
  // NewBlackout: N3's stamps of its first EMERGENCY_STOP and first UNKNOWN.
  std::int64_t transition_stamp_{-1};
  std::int64_t unknown_stamp_{-1};
  bool expected_gear_seen_{false};
  double expected_gear_delay_{0.0};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__ROUTE_STATE_SCRIPT_HPP_
