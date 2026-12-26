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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SENSOR_HEALTH_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SENSOR_HEALTH_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_safety_island_msgs/msg/fault_event.hpp>
#include <autoware_safety_island_msgs/msg/island_sensor_health.hpp>
#include <autoware_safety_island_msgs/msg/sensor_validity.hpp>
#include <sensor_msgs/msg/image.hpp>

#include <cstddef>
#include <cstdint>

namespace autoware::safety_island_test_harness
{

// N17 alone (issue #29): plays the camera (A10) with small rgb8 frames at
// 10 Hz and checks the camera's SensorValidity, the SENSING_BLACKOUT fault to
// N8 and IslandSensorHealth through good frames, frozen frames and good
// frames again. The blackout latches for the drive cycle, so one run tests
// one cause end to end: frozen. Prints one PASS or FAIL line.
class SensorHealthScript : public rclcpp::Node
{
public:
  explicit SensorHealthScript(rclcpp::NodeHandle handle);

private:
  void onTick();
  void onValidity(const autoware_safety_island_msgs::msg::SensorValidity & msg);
  void onFault(const autoware_safety_island_msgs::msg::FaultEvent & msg);
  void onHealth(const autoware_safety_island_msgs::msg::IslandSensorHealth & msg);
  void publishFrame(std::uint32_t pattern);
  void enter(std::size_t phase);
  void fail(const char * what);

  rclcpp::Publisher<sensor_msgs::msg::Image>::SharedPtr pub_image_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::SensorValidity>::SharedPtr sub_validity_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::FaultEvent>::SharedPtr sub_fault_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::IslandSensorHealth>::SharedPtr sub_health_;
  rclcpp::TimerBase::SharedPtr timer_;

  std::size_t phase_{0};
  rclcpp::Time phase_start_;
  std::uint32_t frame_{0};
  std::uint32_t frozen_pattern_{0};
  rclcpp::Time last_good_frame_;
  bool good_frame_sent_{false};

  std::uint32_t valid_seen_{0};
  bool health_valid_seen_{false};
  std::uint32_t blackouts_{0};
  rclcpp::Time blackout_at_;
  bool latched_{false};
  std::uint32_t latched_validity_{0};
  bool health_blackout_seen_{false};
  rclcpp::Time last_validity_;
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SENSOR_HEALTH_SCRIPT_HPP_
