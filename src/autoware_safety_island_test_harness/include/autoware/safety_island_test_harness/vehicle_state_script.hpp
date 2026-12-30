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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__VEHICLE_STATE_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__VEHICLE_STATE_SCRIPT_HPP_

#include "autoware/safety_island_test_harness/companion_publisher.hpp"

#include <rclcpp/rclcpp.hpp>

#include <autoware_safety_island_msgs/msg/fault_event.hpp>
#include <autoware_vehicle_msgs/msg/velocity_report.hpp>
#include <nav_msgs/msg/odometry.hpp>
#include <sensor_msgs/msg/imu.hpp>

#include <cstddef>
#include <cstdint>

namespace autoware::safety_island_test_harness
{

// N4 alone (issue #28): plays a vehicle driving straight, with the chassis
// status and the island IMU (A4) at 100 Hz and the HPC reference odometry
// (B9) at 50 Hz, and checks N4's ego state through an agreeing reference,
// a lost IMU (a wider yaw-rate covariance) and a reference whose position
// walks away (ODOMETRY_DIVERGED to N8, and an island pose that stays with
// the vehicle). Prints one PASS or FAIL line.
class VehicleStateScript : public rclcpp::Node
{
public:
  explicit VehicleStateScript(rclcpp::NodeHandle handle);

private:
  void onTick();
  void onEgo(const nav_msgs::msg::Odometry & msg);
  void onFault(const autoware_safety_island_msgs::msg::FaultEvent & msg);
  void advance();
  void fail(const char * what);

  rclcpp::Publisher<autoware_vehicle_msgs::msg::VelocityReport>::SharedPtr pub_velocity_;
  rclcpp::Publisher<sensor_msgs::msg::Imu>::SharedPtr pub_imu_;
  CompanionPublisher<nav_msgs::msg::Odometry> pub_reference_;
  rclcpp::Subscription<nav_msgs::msg::Odometry>::SharedPtr sub_ego_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::FaultEvent>::SharedPtr sub_fault_;
  rclcpp::TimerBase::SharedPtr timer_;

  // N4's own noise figures, from its parameter file, as variances.
  double imu_yaw_rate_variance_{0.0};
  double chassis_yaw_rate_variance_{0.0};

  std::size_t phase_{0};
  std::uint32_t phase_ticks_{0};
  std::uint64_t ticks_{0};
  double x_{0.0};
  double walk_{0.0};
  bool diverged_{false};
  rclcpp::Time last_ego_;
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__VEHICLE_STATE_SCRIPT_HPP_
