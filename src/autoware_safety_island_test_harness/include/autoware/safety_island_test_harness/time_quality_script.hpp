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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__TIME_QUALITY_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__TIME_QUALITY_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_safety_island_msgs/msg/fault_event.hpp>
#include <autoware_safety_island_msgs/msg/gptp_sync_state.hpp>
#include <autoware_safety_island_msgs/msg/time_base_status.hpp>

#include <cstddef>
#include <cstdint>

namespace autoware::safety_island_test_harness
{

// N12 alone (issue #24): scripts the gPTP sync state of A2 in place of the
// platform's gPTP stack (WP1) and checks the time-base status N12 sends N1
// (A3) through boot, lock, an offset beyond the bound, a lost sync and
// silence. Prints one PASS or FAIL line.
class TimeQualityScript : public rclcpp::Node
{
public:
  explicit TimeQualityScript(rclcpp::NodeHandle handle);

private:
  void onTick();
  void onStatus(const autoware_safety_island_msgs::msg::TimeBaseStatus & msg);
  void fail(const char * what);

  rclcpp::Publisher<autoware_safety_island_msgs::msg::GptpSyncState>::SharedPtr pub_sync_state_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::TimeBaseStatus>::SharedPtr sub_status_;
  rclcpp::TimerBase::SharedPtr timer_;

  // N12's own bound, from its parameter file.
  std::int64_t max_offset_ns_{0};

  std::size_t phase_{0};
  std::uint32_t phase_cycles_{0};
  bool ever_valid_{false};
  rclcpp::Time last_status_;
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__TIME_QUALITY_SCRIPT_HPP_
