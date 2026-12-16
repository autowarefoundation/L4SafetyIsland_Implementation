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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMMAND_MODE_SWITCHER_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMMAND_MODE_SWITCHER_SCRIPT_HPP_

#include <rclcpp/rclcpp.hpp>

#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <autoware_vehicle_msgs/srv/control_mode_command.hpp>
#include <tier4_system_msgs/msg/command_filter_status.hpp>
#include <tier4_system_msgs/msg/command_mode_request.hpp>
#include <tier4_system_msgs/msg/command_mode_status.hpp>
#include <tier4_system_msgs/msg/command_source_status.hpp>
#include <tier4_system_msgs/msg/mode_change_available.hpp>
#include <tier4_system_msgs/srv/select_command_source.hpp>

#include <cstddef>
#include <cstdint>
#include <optional>

namespace autoware::safety_island_test_harness
{

// Scripts the inputs of I3 command_mode_switcher: I2's decided mode (D20),
// I1's source selection service and its source and filter status (D21), the
// vehicle's control mode and its control-mode service, and the HPC's
// transition-completed flag. Drives every transition between the modes I3
// switches, checks the selections I3 asks of the gate and the time each
// transition takes in the script's 10 ms ticks, then holds a transition
// incomplete and a selection unanswered and checks that I3 changes no source
// meanwhile. Prints one PASS or FAIL line.
class CommandModeSwitcherScript : public rclcpp::Node
{
public:
  // A selection I3 asked of the gate.
  struct Selection
  {
    std::uint16_t source;
    bool transition;
  };

  explicit CommandModeSwitcherScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t {
    Startup,
    Transitions,
    HoldIncomplete,
    HoldSelection,
    Done,
  };

  // The selections I3 asked for since the current transition began.
  struct SelectionLog
  {
    std::uint32_t count{0};
    std::optional<Selection> first;
    std::optional<Selection> last;
    std::uint32_t foreign{0};
  };

  void onTick();
  void onStatus(const tier4_system_msgs::msg::CommandModeStatus & msg);
  void onControlModeRequest(
    const autoware_vehicle_msgs::srv::ControlModeCommand::Request & request,
    autoware_vehicle_msgs::srv::ControlModeCommand::Response & response);
  void serveSelection();
  void answerSelection();
  void publishInputs(const rclcpp::Time & now);
  void request(std::uint16_t mode);
  bool complete(std::uint16_t mode) const;
  const tier4_system_msgs::msg::CommandModeStatusItem * item(std::uint16_t mode) const;
  bool runTransitions();
  bool checkTransition(std::uint16_t from, std::uint16_t to);
  bool runHoldIncomplete();
  bool runHoldSelection();
  void advance(Step next);
  void fail(const char * what);

  rclcpp::Publisher<tier4_system_msgs::msg::CommandModeRequest>::SharedPtr pub_request_;
  rclcpp::Publisher<tier4_system_msgs::msg::CommandSourceStatus>::SharedPtr pub_source_status_;
  rclcpp::Publisher<tier4_system_msgs::msg::CommandFilterStatus>::SharedPtr pub_filter_status_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  rclcpp::Publisher<tier4_system_msgs::msg::ModeChangeAvailable>::SharedPtr
    pub_transition_completed_;
  rclcpp::Subscription<tier4_system_msgs::msg::CommandModeStatus>::SharedPtr sub_status_;
  rclcpp::Owned<rclcpp::PollService<tier4_system_msgs::srv::SelectCommandSource>> srv_select_;
  rclcpp::Service<autoware_vehicle_msgs::srv::ControlModeCommand>::SharedPtr srv_control_mode_;
  rclcpp::TimerBase::SharedPtr timer_;

  Step step_{Step::Startup};
  std::uint32_t step_ticks_{0};
  std::uint32_t phase_{0};
  std::uint32_t mark_ticks_{0};
  std::uint32_t mark_count_{0};

  // I2's side.
  std::uint16_t requested_{0};
  std::uint8_t vehicle_{0};

  // I1's side.
  std::uint16_t gate_source_{1};
  bool gate_filter_{false};
  bool hold_selection_{false};
  std::optional<std::int64_t> pending_seq_;
  std::optional<Selection> pending_;
  std::uint32_t selections_while_pending_{0};
  SelectionLog log_{};

  // The vehicle and the HPC.
  std::uint32_t control_mode_requests_{0};
  bool transition_completed_{true};

  std::optional<tier4_system_msgs::msg::CommandModeStatus> status_;
  std::uint32_t statuses_{0};

  // Every ordered pair of distinct switcher modes.
  std::size_t pair_{0};
  bool measuring_{false};
  std::uint32_t transition_ticks_{0};
  std::uint32_t transitions_{0};
  std::uint32_t max_transition_ticks_{0};
  std::uint32_t total_transition_ticks_{0};
  bool finished_{false};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMMAND_MODE_SWITCHER_SCRIPT_HPP_
