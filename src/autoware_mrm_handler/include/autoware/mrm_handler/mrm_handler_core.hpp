// Copyright 2024 TIER IV, Inc.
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

#ifndef AUTOWARE__MRM_HANDLER__MRM_HANDLER_CORE_HPP_
#define AUTOWARE__MRM_HANDLER__MRM_HANDLER_CORE_HPP_

// Core
#include <memory>
#include <optional>
#include <string>
#include <variant>
#include <vector>

// Autoware
#include <autoware_adapi_v1_msgs/msg/mrm_state.hpp>
#include <autoware_adapi_v1_msgs/msg/operation_mode_state.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <autoware_vehicle_msgs/msg/gear_command.hpp>
#include <autoware_vehicle_msgs/msg/hazard_lights_command.hpp>
#include <autoware_vehicle_msgs/msg/turn_indicators_command.hpp>
#include <tier4_system_msgs/msg/emergency_holding_state.hpp>
#include <tier4_system_msgs/msg/mrm_behavior_status.hpp>
#include <tier4_system_msgs/msg/operation_mode_availability.hpp>
#include <tier4_system_msgs/srv/operate_mrm.hpp>

// ROS 2 core
#include <rclcpp/rclcpp.hpp>

#include <diagnostic_msgs/msg/diagnostic_array.hpp>
#include <nav_msgs/msg/odometry.hpp>

namespace autoware::mrm_handler
{

struct HazardLampPolicy
{
  bool emergency;
};

struct TurnIndicatorPolicy
{
  bool emergency;
};

struct Param
{
  int update_rate;
  double timeout_operation_mode_availability;
  double timeout_call_mrm_behavior;
  double timeout_cancel_mrm_behavior;
  bool use_emergency_holding;
  double timeout_emergency_recovery;
  bool use_parking_after_stopped;
  bool use_pull_over;
  bool use_comfortable_stop;
  HazardLampPolicy turning_hazard_on{};
  TurnIndicatorPolicy turning_indicator_on{};
};

class MrmHandler : public rclcpp::Node
{
public:
  explicit MrmHandler(rclcpp::NodeHandle handle);

private:
  // type
  enum RequestType { CALL, CANCEL };

  // Subscribers with callback
  rclcpp::Subscription<tier4_system_msgs::msg::OperationModeAvailability>::SharedPtr
    sub_operation_mode_availability_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr sub_island_mode_;
  // Subscribers without callback
  rclcpp::PollingSubscription<nav_msgs::msg::Odometry> sub_odom_;
  rclcpp::PollingSubscription<autoware_vehicle_msgs::msg::ControlModeReport> sub_control_mode_;
  rclcpp::PollingSubscription<tier4_system_msgs::msg::MrmBehaviorStatus> sub_mrm_pull_over_status_;
  rclcpp::PollingSubscription<tier4_system_msgs::msg::MrmBehaviorStatus>
    sub_mrm_comfortable_stop_status_;
  rclcpp::PollingSubscription<tier4_system_msgs::msg::MrmBehaviorStatus>
    sub_mrm_emergency_stop_status_;
  // Island: the HPC's E2E interfaces (design V1.0 section 8.1) are callback
  // subscriptions keeping the newest message; nano-ros refuses a polling
  // subscription on an E2E companion topic.
  rclcpp::Subscription<autoware_adapi_v1_msgs::msg::OperationModeState>::SharedPtr
    sub_operation_mode_state_;
  std::optional<autoware_adapi_v1_msgs::msg::OperationModeState> operation_mode_state_;
  rclcpp::Subscription<autoware_vehicle_msgs::msg::GearCommand>::SharedPtr sub_gear_cmd_;
  std::optional<autoware_vehicle_msgs::msg::GearCommand> gear_cmd_;

  tier4_system_msgs::msg::OperationModeAvailability::ConstSharedPtr operation_mode_availability_;
  autoware_safety_island_msgs::msg::IslandMode::ConstSharedPtr island_mode_;

  void onOperationModeAvailability(
    const tier4_system_msgs::msg::OperationModeAvailability::ConstSharedPtr & msg);
  void onIslandMode(const autoware_safety_island_msgs::msg::IslandMode::ConstSharedPtr & msg);

  // Publisher

  // rclcpp::Publisher<tier4_vehicle_msgs::msg::ShiftStamped>::SharedPtr pub_shift_;
  // rclcpp::Publisher<tier4_vehicle_msgs::msg::TurnSignal>::SharedPtr pub_turn_signal_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::TurnIndicatorsCommand>::SharedPtr
    pub_turn_indicator_cmd_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::HazardLightsCommand>::SharedPtr pub_hazard_cmd_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::GearCommand>::SharedPtr pub_gear_cmd_;

  void publishTurnIndicatorCmd();
  void publishHazardCmd();
  void publishGearCmd();

  rclcpp::Publisher<autoware_adapi_v1_msgs::msg::MrmState>::SharedPtr pub_mrm_state_;

  autoware_adapi_v1_msgs::msg::MrmState mrm_state_;
  void publishMrmState();

  rclcpp::Publisher<tier4_system_msgs::msg::EmergencyHoldingState>::SharedPtr
    pub_emergency_holding_;
  void publishEmergencyHolding();

  // Clients
  using OperateMrmClient = rclcpp::Owned<rclcpp::PollClient<tier4_system_msgs::srv::OperateMrm>>;
  mutable OperateMrmClient client_mrm_pull_over_;
  mutable OperateMrmClient client_mrm_comfortable_stop_;
  mutable OperateMrmClient client_mrm_emergency_stop_;

  bool requestMrmBehavior(
    const decltype(autoware_adapi_v1_msgs::msg::MrmState::behavior) & mrm_behavior,
    RequestType request_type) const;
  struct PendingMrmRequest
  {
    rclcpp::PollClient<tier4_system_msgs::srv::OperateMrm>::FutureAndRequestId future;
    rclcpp::Time deadline;
    decltype(autoware_adapi_v1_msgs::msg::MrmState::behavior) behavior;
    bool operate;
  };
  mutable std::vector<PendingMrmRequest> pending_mrm_requests_;
  void checkMrmBehaviorResponses();
  void logMrmCallingResult(
    const tier4_system_msgs::srv::OperateMrm::Response & result, const std::string & behavior,
    bool is_call) const;

  // Timer
  rclcpp::TimerBase::SharedPtr timer_;

  // Parameters
  Param param_;

  bool isDataReady();
  void onTimer();
  void callMrmOnArrival();
  bool was_emergency_on_arrival_ = false;
  bool was_mrm_ended_ = false;

  // Heartbeat
  rclcpp::Time stamp_operation_mode_availability_;
  std::optional<rclcpp::Time> stamp_current_operation_mode_become_unavailable_ = std::nullopt;
  bool is_operation_mode_availability_timeout;
  void checkOperationModeAvailabilityTimeout();
  // Island: set by the availability's deadline event, cleared on an arrival.
  bool availability_deadline_missed_{false};
  void onOperationModeAvailabilityDeadlineMissed(rclcpp::QOSDeadlineRequestedInfo & info);

  // Algorithm
  bool is_emergency_holding_ = false;
  uint8_t last_gear_command_{autoware_vehicle_msgs::msg::GearCommand::DRIVE};
  void transitionTo(const int new_state);
  void updateMrmState();
  void operateMrm();
  void handleFailedRequest();
  decltype(autoware_adapi_v1_msgs::msg::MrmState::behavior) getCurrentMrmBehavior();
  bool isStopped();
  bool isEmergency();
  bool isMrmRequested() const;
  bool isEmergencyStopRequested() const;
  bool isMrmEnded() const;
  bool isControlModeAutonomous();
  bool isPullOverStatusAvailable();
  bool isComfortableStopStatusAvailable();
  bool isEmergencyStopStatusAvailable();
  bool isArrivedAtGoal();
  bool isAvailableCurrentOperationMode();
  decltype(autoware_adapi_v1_msgs::msg::OperationModeState::mode) getCurrentOperationMode();
};

}  // namespace autoware::mrm_handler

#endif  // AUTOWARE__MRM_HANDLER__MRM_HANDLER_CORE_HPP_
