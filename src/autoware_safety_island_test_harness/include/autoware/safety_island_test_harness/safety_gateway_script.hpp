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
#include <autoware_safety_island_msgs/msg/hpc_capability.hpp>
#include <autoware_safety_island_msgs/msg/time_base_status.hpp>
#include <std_msgs/msg/u_int8_multi_array.hpp>

#include <cstddef>
#include <cstdint>
#include <vector>

namespace autoware::safety_island_test_harness
{

// N1 alone (issue #25): plays the HPC on the capability vector (section 8.1)
// as SI-E2E companion frames it writes byte by byte, a consumer of it that
// requires E2E (as N2 does), N12's time-base status (A3) and N8. Good frames
// raise no event; each scripted bad frame (CRC, Data ID, repeated, over the
// age limit) exactly one E2E_VERIFY_FAIL from N1; an invalid time base one
// TIME_BASE_INVALID, and then a good frame is late: not delivered, one
// E2E_VERIFY_FAIL. Prints one PASS or FAIL line.
class SafetyGatewayScript : public rclcpp::Node
{
public:
  explicit SafetyGatewayScript(rclcpp::NodeHandle handle);

private:
  void onTick();
  void onFault(const autoware_safety_island_msgs::msg::FaultEvent & msg);
  std::vector<std::uint8_t> frame(std::uint16_t data_id, std::int64_t age_ms);
  void send(const std::vector<std::uint8_t> & message);
  void sendGood();
  void publishTimeBase(bool valid);
  void next();
  void fail(const char * what);

  rclcpp::Publisher<std_msgs::msg::UInt8MultiArray>::SharedPtr pub_companion_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::HpcCapability>::SharedPtr sub_capability_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::TimeBaseStatus>::SharedPtr pub_time_base_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::FaultEvent>::SharedPtr sub_fault_;
  rclcpp::TimerBase::SharedPtr timer_;

  std::vector<std::uint8_t> last_good_;
  std::size_t phase_{0};
  std::uint32_t phase_ticks_{0};
  std::uint8_t counter_{0};
  std::uint32_t received_{0};
  std::uint32_t received_before_{0};
  std::uint32_t e2e_faults_{0};
  std::uint32_t time_base_faults_{0};
  std::uint32_t other_faults_{0};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__SAFETY_GATEWAY_SCRIPT_HPP_
