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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMMAND_MODE_DECIDER_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMMAND_MODE_DECIDER_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_safety_island_msgs/msg/fault_event.hpp>
#include <autoware_safety_island_msgs/msg/fault_verdict.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_system_msgs/srv/change_operation_mode.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <tier4_system_msgs/msg/command_mode_request.hpp>
#include <tier4_system_msgs/msg/command_mode_status.hpp>
#include <tier4_system_msgs/msg/mode_change_available.hpp>

#include <array>
#include <cstdint>
#include <optional>

namespace autoware::safety_island_test_harness
{

// Scripts the inputs of I2 command_mode_decider: N3's island mode (D15), N8's
// fault verdict (D14), the vehicle's control mode and the HPC's operation-mode
// request, and stubs I3's command mode status (a feedback edge,
// docs/PLAN-S32Z2.md section 2.1). Drives every row of the decision table
// with the stop and then the autonomous request, checks each decided mode
// and the rank order, then decides on I9's failed nominal solve (a DEGRADE
// verdict with NOMINAL_CONTROLLER_FAILED), then silences the island inputs.
// Prints one PASS or FAIL line.
class CommandModeDeciderScript : public rclcpp::Node
{
public:
  explicit CommandModeDeciderScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t {
    Startup,
    RowsStopRequested,
    Engage,
    RowsAutonomousRequested,
    NominalFailed,
    Silent,
    Resumed,
    Done,
  };

  static constexpr std::size_t kIslandModes = 11;
  static constexpr std::size_t kSeverities = 4;
  using Decisions = std::array<std::array<std::uint16_t, kSeverities>, kIslandModes>;

  void onTick();
  void onRequest(const tier4_system_msgs::msg::CommandModeRequest & msg);
  void publishInputs(const rclcpp::Time & now);
  bool runRows(const Decisions & expected, Decisions & observed);
  bool checkRankOrder(const Decisions & observed, const char * request);
  bool settled(std::uint16_t mode);
  void advance(Step next);
  void fail(const char * what);

  rclcpp::Publisher<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr pub_island_mode_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::FaultVerdict>::SharedPtr pub_fault_verdict_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  rclcpp::Publisher<tier4_system_msgs::msg::ModeChangeAvailable>::SharedPtr
    pub_transition_available_;
  rclcpp::Publisher<tier4_system_msgs::msg::CommandModeStatus>::SharedPtr pub_status_;
  rclcpp::Subscription<tier4_system_msgs::msg::CommandModeRequest>::SharedPtr sub_request_;
  rclcpp::Owned<rclcpp::PollClient<autoware_system_msgs::srv::ChangeOperationMode>>
    client_operation_mode_;
  std::optional<
    rclcpp::PollClient<autoware_system_msgs::srv::ChangeOperationMode>::FutureAndRequestId>
    pending_change_;
  rclcpp::TimerBase::SharedPtr timer_;

  Step step_{Step::Startup};
  std::uint32_t step_ticks_{0};
  std::uint32_t stable_ticks_{0};
  std::size_t row_{0};
  bool row_started_{false};
  std::uint8_t island_mode_{autoware_safety_island_msgs::msg::IslandMode::MODE_STANDBY};
  std::uint8_t severity_{autoware_safety_island_msgs::msg::FaultVerdict::SEVERITY_NONE};
  std::uint32_t fault_code_{autoware_safety_island_msgs::msg::FaultEvent::CODE_NONE};
  bool island_silent_{false};
  bool change_sent_{false};
  bool have_decided_{false};
  std::uint16_t decided_{0};
  std::uint32_t requests_{0};
  Decisions observed_stop_{};
  Decisions observed_autonomous_{};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMMAND_MODE_DECIDER_SCRIPT_HPP_
