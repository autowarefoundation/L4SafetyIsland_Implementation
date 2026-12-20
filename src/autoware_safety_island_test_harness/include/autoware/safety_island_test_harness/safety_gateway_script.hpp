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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SAFETY_GATEWAY_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SAFETY_GATEWAY_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_safety_island_msgs/msg/fault_event.hpp>
#include <autoware_safety_island_msgs/msg/hpc_heartbeat.hpp>
#include <autoware_safety_island_msgs/msg/island_sensor_health.hpp>
#include <autoware_safety_island_msgs/msg/island_state.hpp>
#include <autoware_safety_island_msgs/msg/time_base_status.hpp>

#include <cstddef>
#include <cstdint>
#include <memory>
#include <vector>

namespace autoware::safety_island_test_harness
{

// One design V1.0 section 8.1 row: publishes on the HPC topic and counts the
// frames N1 forwards on the verified one.
class GatewayRow
{
public:
  virtual ~GatewayRow() = default;
  virtual void publish() = 0;
  virtual const char * name() const = 0;
  std::uint32_t verified{0};
};

// N1 alone (issue #25): plays the HPC on every section 8.1 row, N12's
// time-base status (A3) and the island's section 8.2 producers, and checks
// N1's verified outputs, its E2E_VERIFY_FAIL and TIME_BASE_INVALID events and
// its egress. Prints one PASS or FAIL line.
class SafetyGatewayScript : public rclcpp::Node
{
public:
  explicit SafetyGatewayScript(rclcpp::NodeHandle handle);

private:
  void onTick();
  void onFault(const autoware_safety_island_msgs::msg::FaultEvent & msg);
  void onVerifiedHeartbeat(const autoware_safety_island_msgs::msg::HpcHeartbeat & msg);
  void publishTimeBase(bool valid);
  void publishHeartbeat();
  void next();
  void fail(const char * what);

  std::vector<std::unique_ptr<GatewayRow>> rows_;
  std::size_t refuge_row_{0};
  rclcpp::Publisher<autoware_safety_island_msgs::msg::HpcHeartbeat>::SharedPtr pub_heartbeat_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::HpcHeartbeat>::SharedPtr
    sub_verified_heartbeat_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::TimeBaseStatus>::SharedPtr pub_time_base_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::IslandState>::SharedPtr pub_island_state_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::IslandSensorHealth>::SharedPtr
    pub_sensor_health_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::FaultEvent>::SharedPtr sub_fault_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::IslandState>::SharedPtr sub_out_state_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::IslandSensorHealth>::SharedPtr
    sub_out_sensor_health_;
  rclcpp::TimerBase::SharedPtr timer_;

  std::size_t phase_{0};
  std::uint32_t phase_ticks_{0};
  std::uint32_t heartbeat_sequence_{0};
  std::uint32_t verified_heartbeats_{0};
  std::uint32_t verified_before_{0};
  std::uint32_t wrong_heartbeats_{0};
  std::uint32_t e2e_faults_{0};
  std::uint32_t time_base_faults_{0};
  std::uint32_t other_faults_{0};
  std::uint32_t out_states_{0};
  std::uint32_t out_sensor_health_{0};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SAFETY_GATEWAY_SCRIPT_HPP_
