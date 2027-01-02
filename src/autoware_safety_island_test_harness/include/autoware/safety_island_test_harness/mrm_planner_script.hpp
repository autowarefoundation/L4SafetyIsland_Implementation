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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_PLANNER_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_PLANNER_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_adapi_v1_msgs/msg/mrm_state.hpp>
#include <autoware_planning_msgs/msg/trajectory.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_vehicle_msgs/msg/gear_command.hpp>
#include <geometry_msgs/msg/accel_with_covariance_stamped.hpp>
#include <nav_msgs/msg/odometry.hpp>

#include <cstddef>
#include <cstdint>

namespace autoware::safety_island_test_harness
{

// N7 alone (issue #37): plays N3's island mode (D17), N1's last valid
// trajectory (B5, a lane that curves through a transition) and N4's ego
// state. The vehicle follows N7's trajectory exactly: it drives at the speed
// of the trajectory's first point along the lane. Before the bounded stop:
// no trajectory and no gear, the state NORMAL. In MRM_EXECUTE: every
// trajectory has 2 to 50 points in the map frame, a speed that never rises
// and an acceleration within N7's deceleration (from its parameter file);
// the gear is DRIVE until the state reports MRM_SUCCEEDED (standstill
// reached), then PARK. Prints one PASS or FAIL line.
class MrmPlannerScript : public rclcpp::Node
{
public:
  explicit MrmPlannerScript(rclcpp::NodeHandle handle);

private:
  void onTick();
  void onTrajectory(const autoware_planning_msgs::msg::Trajectory & msg);
  void onGear(const autoware_vehicle_msgs::msg::GearCommand & msg);
  void onState(const autoware_adapi_v1_msgs::msg::MrmState & msg);
  void fail(const char * what);

  rclcpp::Publisher<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr pub_mode_;
  rclcpp::Publisher<autoware_planning_msgs::msg::Trajectory>::SharedPtr pub_trajectory_;
  rclcpp::Publisher<nav_msgs::msg::Odometry>::SharedPtr pub_kinematic_state_;
  rclcpp::Publisher<geometry_msgs::msg::AccelWithCovarianceStamped>::SharedPtr pub_acceleration_;
  rclcpp::Subscription<autoware_planning_msgs::msg::Trajectory>::SharedPtr sub_trajectory_;
  rclcpp::Subscription<autoware_vehicle_msgs::msg::GearCommand>::SharedPtr sub_gear_;
  rclcpp::Subscription<autoware_adapi_v1_msgs::msg::MrmState>::SharedPtr sub_state_;
  rclcpp::TimerBase::SharedPtr timer_;

  // N7's own deceleration, from its parameter file.
  double deceleration_{0.0};

  std::uint64_t ticks_{0};
  bool active_{false};
  double s_{0.0};
  double speed_{0.0};
  double acceleration_{0.0};
  std::uint32_t trajectories_{0};
  std::uint32_t drives_{0};
  bool succeeded_{false};
  bool parked_{false};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__MRM_PLANNER_SCRIPT_HPP_
