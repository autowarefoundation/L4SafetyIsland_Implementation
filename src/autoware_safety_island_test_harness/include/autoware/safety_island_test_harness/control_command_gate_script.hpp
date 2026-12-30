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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__CONTROL_COMMAND_GATE_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__CONTROL_COMMAND_GATE_SCRIPT_HPP_

#include "autoware/safety_island_test_harness/companion_publisher.hpp"

#include <rclcpp/rclcpp.hpp>

#include <autoware_control_msgs/msg/control.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <autoware_vehicle_msgs/msg/gear_command.hpp>
#include <autoware_vehicle_msgs/msg/hazard_lights_command.hpp>
#include <autoware_vehicle_msgs/msg/steering_report.hpp>
#include <autoware_vehicle_msgs/msg/turn_indicators_command.hpp>
#include <geometry_msgs/msg/accel_with_covariance_stamped.hpp>
#include <nav_msgs/msg/odometry.hpp>
#include <tier4_system_msgs/msg/command_source_status.hpp>
#include <tier4_system_msgs/srv/select_command_source.hpp>

#include <cstdint>
#include <vector>

namespace autoware::safety_island_test_harness
{

// I1 control_command_gate alone (issue #9). The script plays I3 (the
// SelectCommandSource calls, D21), the connected command sources stop (I5),
// main (I9 and N1) and emergency_stop (I6 and I7), and the vehicle state;
// the reserved sources have no publisher. Steps:
//   1. Nothing runs but the gate: it outputs its built-in stop.
//   2. Arbitration: each connected source, selected in design V1.0 section
//      10.4 order, alone reaches the output; a reserved or unknown source is
//      refused and the output stays on the selected one.
//   3. Filter limits: an out-of-limit command leaves the gate within the
//      nominal filter's limits, and within the transition filter's when the
//      selection asks for the transition.
//   4. Every scripted publisher stops: the selected source times out and the
//      gate falls to its built-in stop, holding the last steering angle.
// Prints one PASS or FAIL line.
class ControlCommandGateScript : public rclcpp::Node
{
public:
  explicit ControlCommandGateScript(rclcpp::NodeHandle handle);

private:
  using Control = autoware_control_msgs::msg::Control;
  using GearCommand = autoware_vehicle_msgs::msg::GearCommand;
  using TurnIndicatorsCommand = autoware_vehicle_msgs::msg::TurnIndicatorsCommand;
  using HazardLightsCommand = autoware_vehicle_msgs::msg::HazardLightsCommand;
  using SelectCommandSource = tier4_system_msgs::srv::SelectCommandSource;
  using CommandSourceStatus = tier4_system_msgs::msg::CommandSourceStatus;
  using SelectClient = rclcpp::Owned<rclcpp::PollClient<SelectCommandSource>>;

  enum class Step : std::uint8_t {
    Builtin,
    Select,
    Selected,
    Refuse,
    Refused,
    FilterNominal,
    FilterTransition,
    Silence,
    Done
  };

  struct Source
  {
    std::uint16_t id;
    const char * name;
    float acceleration;
    std::uint8_t gear;
    rclcpp::Publisher<Control>::SharedPtr control;
    CompanionPublisher<GearCommand> gear_pub;
    CompanionPublisher<TurnIndicatorsCommand> turn_indicators;
    CompanionPublisher<HazardLightsCommand> hazard_lights;
  };

  struct Limits
  {
    double vel_lim;
    double steer_cmd_lim;
    double steer_rate_lim;
    double lon_acc_lim;
    double lon_jerk_lim;
  };

  void onTick();
  void onControl(const Control & msg);
  void onGear(const GearCommand & msg);
  void onTurnIndicators(const TurnIndicatorsCommand & msg);
  void onHazardLights(const HazardLightsCommand & msg);
  void onSourceStatus(const CommandSourceStatus & msg);

  void publishSources(const rclcpp::Time & now);
  void publishVehicle(const rclcpp::Time & now);
  bool sendSelect(std::uint16_t source, bool transition);
  int takeSelectResponse();
  void resetObservation();
  bool isBuiltinStop() const;
  bool withinLimits(const Limits & limits, const char * filter);
  Limits readLimits(const char * prefix);
  void fail(const char * what);

  std::vector<Source> sources_;
  rclcpp::Publisher<nav_msgs::msg::Odometry>::SharedPtr pub_kinematic_state_;
  rclcpp::Publisher<geometry_msgs::msg::AccelWithCovarianceStamped>::SharedPtr pub_acceleration_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::SteeringReport>::SharedPtr pub_steering_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  rclcpp::Subscription<Control>::SharedPtr sub_control_;
  rclcpp::Subscription<GearCommand>::SharedPtr sub_gear_;
  rclcpp::Subscription<TurnIndicatorsCommand>::SharedPtr sub_turn_indicators_;
  rclcpp::Subscription<HazardLightsCommand>::SharedPtr sub_hazard_lights_;
  rclcpp::Subscription<CommandSourceStatus>::SharedPtr sub_source_status_;
  SelectClient client_select_;
  bool select_pending_{false};
  rclcpp::PollClient<SelectCommandSource>::FutureAndRequestId select_future_;
  rclcpp::TimerBase::SharedPtr timer_;

  double builtin_acceleration_;
  Limits nominal_;
  Limits transition_;

  Step step_{Step::Builtin};
  rclcpp::Time step_start_;
  std::size_t selecting_{0};
  std::size_t refusing_{0};
  std::size_t selected_{0};
  bool sources_on_{false};
  bool excess_{false};
  bool limits_armed_{false};
  rclcpp::Time limits_from_;
  float excess_steering_{0.0F};
  bool finished_{false};

  // Observation of the gate's output since the last reset.
  std::uint32_t source_status_{0};
  bool have_source_status_{false};
  std::size_t controls_{0};
  Control last_control_{};
  bool have_last_control_{false};
  float held_steering_{0.0F};
  std::uint8_t last_gear_{0};
  std::size_t gears_{0};
  std::size_t foreign_gears_{0};
  std::uint8_t last_turn_indicators_{0};
  std::uint8_t last_hazard_lights_{0};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__CONTROL_COMMAND_GATE_SCRIPT_HPP_
