// Copyright 2024 TIER IV, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS, WITHOUT WARRANTIES OR
// CONDITIONS OF ANY KIND, either express or implied. See the License for the specific language
// governing permissions and limitations under the License.

#include "autoware/mrm_handler/mrm_handler_core.hpp"

#include <chrono>
#include <memory>
#include <string>
#include <utility>

namespace autoware::mrm_handler
{

namespace
{
const char * behavior2string(const int behavior)
{
  using autoware_adapi_v1_msgs::msg::MrmState;
  if (behavior == MrmState::NONE) {
    return "NONE";
  }
  if (behavior == MrmState::PULL_OVER) {
    return "PULL_OVER";
  }
  if (behavior == MrmState::COMFORTABLE_STOP) {
    return "COMFORTABLE_STOP";
  }
  if (behavior == MrmState::EMERGENCY_STOP) {
    return "EMERGENCY_STOP";
  }
  const auto msg = "invalid behavior: " + std::to_string(behavior);
  throw std::runtime_error(msg);
}
}  // namespace

MrmHandler::MrmHandler(rclcpp::NodeHandle handle) : rclcpp::Node(handle, "mrm_handler")
{
  // Parameter
  param_.update_rate = declare_parameter<int>("update_rate", 10);
  param_.timeout_operation_mode_availability =
    declare_parameter<double>("timeout_operation_mode_availability", 0.5);
  param_.timeout_call_mrm_behavior = declare_parameter<double>("timeout_call_mrm_behavior", 0.01);
  param_.timeout_cancel_mrm_behavior =
    declare_parameter<double>("timeout_cancel_mrm_behavior", 0.01);
  param_.use_emergency_holding = declare_parameter<bool>("use_emergency_holding", false);
  param_.timeout_emergency_recovery = declare_parameter<double>("timeout_emergency_recovery", 5.0);
  param_.use_parking_after_stopped = declare_parameter<bool>("use_parking_after_stopped", false);
  param_.use_pull_over = declare_parameter<bool>("use_pull_over", false);
  param_.use_comfortable_stop = declare_parameter<bool>("use_comfortable_stop", false);
  param_.turning_hazard_on.emergency = declare_parameter<bool>("turning_hazard_on.emergency", true);
  param_.turning_indicator_on.emergency =
    declare_parameter<bool>("turning_indicator_on.emergency", true);

  using std::placeholders::_1;

  // Subscribers with callback
  // Island: the image keeps the availability's requested deadline from the
  // contract (timeout_operation_mode_availability) and reports a silent one.
  rclcpp::SubscriptionOptions availability_options;
  availability_options.event_callbacks.deadline_callback =
    [this](rclcpp::QOSDeadlineRequestedInfo & info) {
      onOperationModeAvailabilityDeadlineMissed(info);
    };
  sub_operation_mode_availability_ =
    create_subscription<tier4_system_msgs::msg::OperationModeAvailability>(
      "~/input/operation_mode_availability", rclcpp::QoS{1},
      std::bind(&MrmHandler::onOperationModeAvailability, this, _1), availability_options);
  sub_island_mode_ = create_subscription<autoware_safety_island_msgs::msg::IslandMode>(
    "~/input/island_mode", rclcpp::QoS{1}, std::bind(&MrmHandler::onIslandMode, this, _1));
  sub_operation_mode_state_ = create_subscription<autoware_adapi_v1_msgs::msg::OperationModeState>(
    "~/input/api/operation_mode/state", rclcpp::QoS{1},
    [this](const autoware_adapi_v1_msgs::msg::OperationModeState & msg) {
      operation_mode_state_ = msg;
    });
  sub_gear_cmd_ = create_subscription<autoware_vehicle_msgs::msg::GearCommand>(
    "~/input/gear", rclcpp::QoS{1},
    [this](const autoware_vehicle_msgs::msg::GearCommand & msg) { gear_cmd_ = msg; });

  // Subscribers without callback
  create_polling_subscription(sub_odom_, "~/input/odometry", rclcpp::QoS{1});
  create_polling_subscription(sub_control_mode_, "~/input/control_mode", rclcpp::QoS{1});
  create_polling_subscription(
    sub_mrm_pull_over_status_, "~/input/mrm/pull_over/status", rclcpp::QoS{1});
  create_polling_subscription(
    sub_mrm_comfortable_stop_status_, "~/input/mrm/comfortable_stop/status", rclcpp::QoS{1});
  create_polling_subscription(
    sub_mrm_emergency_stop_status_, "~/input/mrm/emergency_stop/status", rclcpp::QoS{1});

  // Publisher
  pub_turn_indicator_cmd_ = create_publisher<autoware_vehicle_msgs::msg::TurnIndicatorsCommand>(
    "~/output/turn_indicators", rclcpp::QoS{1});
  pub_hazard_cmd_ = create_publisher<autoware_vehicle_msgs::msg::HazardLightsCommand>(
    "~/output/hazard", rclcpp::QoS{1});
  pub_gear_cmd_ =
    create_publisher<autoware_vehicle_msgs::msg::GearCommand>("~/output/gear", rclcpp::QoS{1});
  pub_mrm_state_ =
    create_publisher<autoware_adapi_v1_msgs::msg::MrmState>("~/output/mrm/state", rclcpp::QoS{1});
  pub_emergency_holding_ = create_publisher<tier4_system_msgs::msg::EmergencyHoldingState>(
    "~/output/emergency_holding", rclcpp::QoS{1});

  // Clients
  client_mrm_pull_over_ = create_client<tier4_system_msgs::srv::OperateMrm>(
    "~/output/mrm/pull_over/operate", rclcpp::ServicesQoS());
  client_mrm_comfortable_stop_ = create_client<tier4_system_msgs::srv::OperateMrm>(
    "~/output/mrm/comfortable_stop/operate", rclcpp::ServicesQoS());
  client_mrm_emergency_stop_ = create_client<tier4_system_msgs::srv::OperateMrm>(
    "~/output/mrm/emergency_stop/operate", rclcpp::ServicesQoS());

  // Initialize
  mrm_state_.stamp = this->now();
  mrm_state_.state = autoware_adapi_v1_msgs::msg::MrmState::NORMAL;
  mrm_state_.behavior = autoware_adapi_v1_msgs::msg::MrmState::NONE;
  is_operation_mode_availability_timeout = false;
  pending_mrm_requests_.reserve(3);

  // Timer
  const auto update_period_ns = rclcpp::Rate(param_.update_rate).period();
  timer_ = rclcpp::create_timer(
    this, get_clock(), update_period_ns, std::bind(&MrmHandler::onTimer, this));
  RCLCPP_INFO(
    get_logger(), "MRM handler up: %d Hz, availability timeout %.3f s", param_.update_rate,
    param_.timeout_operation_mode_availability);
}

void MrmHandler::onOperationModeAvailability(
  const tier4_system_msgs::msg::OperationModeAvailability::ConstSharedPtr & msg)
{
  stamp_operation_mode_availability_ = this->now();
  operation_mode_availability_ = msg;
  availability_deadline_missed_ = false;
  const bool skip_emergency_holding_check = !param_.use_emergency_holding || is_emergency_holding_;

  if (skip_emergency_holding_check) {
    callMrmOnArrival();
    return;
  }

  if (isAvailableCurrentOperationMode()) {
    stamp_current_operation_mode_become_unavailable_.reset();
    callMrmOnArrival();
    return;
  }

  // If no timestamp is available, the ego autonomous mode just became unavailable and the current
  // time is recorded.
  stamp_current_operation_mode_become_unavailable_ =
    (!stamp_current_operation_mode_become_unavailable_.has_value())
      ? this->now()
      : stamp_current_operation_mode_become_unavailable_;

  // Check if autonomous mode unavailable time is larger than timeout threshold.
  const auto emergency_duration =
    (this->now() - stamp_current_operation_mode_become_unavailable_.value()).seconds();
  is_emergency_holding_ = (emergency_duration > param_.timeout_emergency_recovery);
  callMrmOnArrival();
}

// Island: the availability stayed silent for its requested deadline. Act now,
// as on an arrival, not at the next tick (design V1.0 section 9.2).
void MrmHandler::onOperationModeAvailabilityDeadlineMissed(
  rclcpp::QOSDeadlineRequestedInfo & /*info*/)
{
  availability_deadline_missed_ = true;
  checkOperationModeAvailabilityTimeout();
  callMrmOnArrival();
}

void MrmHandler::onIslandMode(
  const autoware_safety_island_msgs::msg::IslandMode::ConstSharedPtr & msg)
{
  island_mode_ = msg;
  callMrmOnArrival();
}

// Island: act on the input that makes the emergency, not on the next tick
// (design V1.0 section 9.2; the call_mrm path of mrm_handler.contract.yaml).
void MrmHandler::callMrmOnArrival()
{
  if (!isDataReady()) {
    return;
  }
  const bool is_emergency = isEmergency() && !isMrmEnded();
  const bool became_emergency = is_emergency && !was_emergency_on_arrival_;
  was_emergency_on_arrival_ = is_emergency;
  if (became_emergency) {
    onTimer();
  }
}

// Island: the MRM request of N3 (D16) is its mode. EMERGENCY_STOP (B4) forces
// the emergency stop; MRM_EXECUTE and MRM_COMPLETE leave the behaviour to the
// availability, as Autoware selects it. SAFE_STOP requests no MRM: it ends one.
bool MrmHandler::isMrmRequested() const
{
  using autoware_safety_island_msgs::msg::IslandMode;
  if (!island_mode_) return false;
  switch (island_mode_->mode) {
    case IslandMode::MODE_MRM_EXECUTE:
    case IslandMode::MODE_MRM_COMPLETE:
    case IslandMode::MODE_EMERGENCY_STOP:
      return true;
    default:
      return false;
  }
}

bool MrmHandler::isEmergencyStopRequested() const
{
  using autoware_safety_island_msgs::msg::IslandMode;
  if (!island_mode_) return false;
  return island_mode_->mode == IslandMode::MODE_EMERGENCY_STOP;
}

// Island: in SAFE_STOP the vehicle is at standstill and I5 secures it (design
// V1.0 sections 3.1 and 6.3): the MRM has succeeded.
bool MrmHandler::isMrmEnded() const
{
  using autoware_safety_island_msgs::msg::IslandMode;
  if (!island_mode_) return false;
  return island_mode_->mode == IslandMode::MODE_SAFE_STOP;
}

void MrmHandler::publishTurnIndicatorCmd()
{
  using autoware_vehicle_msgs::msg::TurnIndicatorsCommand;
  TurnIndicatorsCommand msg;

  msg.stamp = this->now();
  if (param_.turning_indicator_on.emergency && isEmergency()) {
    msg.command = TurnIndicatorsCommand::DISABLE;
  } else {
    msg.command = TurnIndicatorsCommand::NO_COMMAND;
  }

  pub_turn_indicator_cmd_->publish(msg);
}

void MrmHandler::publishHazardCmd()
{
  using autoware_vehicle_msgs::msg::HazardLightsCommand;
  HazardLightsCommand msg;

  msg.stamp = this->now();
  if (param_.turning_hazard_on.emergency && isEmergency()) {
    msg.command = HazardLightsCommand::ENABLE;
  } else {
    msg.command = HazardLightsCommand::NO_COMMAND;
  }

  pub_hazard_cmd_->publish(msg);
}

void MrmHandler::publishGearCmd()
{
  using autoware_vehicle_msgs::msg::GearCommand;
  GearCommand msg;
  msg.stamp = this->now();

  if (isEmergency()) {
    // gear command is created within mrm_handler
    msg.command =
      (param_.use_parking_after_stopped && isStopped()) ? GearCommand::PARK : last_gear_command_;
  } else {
    // use the same gear as the input gear
    const auto & gear = gear_cmd_;
    msg.command = (!gear) ? last_gear_command_ : gear->command;
    last_gear_command_ = msg.command;
  }

  pub_gear_cmd_->publish(msg);
}

void MrmHandler::publishMrmState()
{
  mrm_state_.stamp = this->now();
  pub_mrm_state_->publish(mrm_state_);
}

void MrmHandler::publishEmergencyHolding()
{
  tier4_system_msgs::msg::EmergencyHoldingState msg;
  msg.stamp = this->now();
  msg.is_holding = is_emergency_holding_;
  pub_emergency_holding_->publish(msg);
}

void MrmHandler::operateMrm()
{
  using autoware_adapi_v1_msgs::msg::MrmState;

  if (mrm_state_.state == MrmState::NORMAL) {
    // Cancel MRM behavior when returning to NORMAL state
    const auto current_mrm_behavior = MrmState::NONE;
    if (current_mrm_behavior == mrm_state_.behavior) {
      return;
    }
    if (requestMrmBehavior(mrm_state_.behavior, RequestType::CANCEL)) {
      mrm_state_.behavior = current_mrm_behavior;
    } else {
      handleFailedRequest();
    }
    return;
  }
  if (mrm_state_.state == MrmState::MRM_OPERATING) {
    const auto current_mrm_behavior = getCurrentMrmBehavior();
    if (current_mrm_behavior == mrm_state_.behavior) {
      return;
    }
    if (!requestMrmBehavior(mrm_state_.behavior, RequestType::CANCEL)) {
      handleFailedRequest();
    } else if (requestMrmBehavior(current_mrm_behavior, RequestType::CALL)) {
      mrm_state_.behavior = current_mrm_behavior;
    } else {
      handleFailedRequest();
    }
    return;
  }
  if (mrm_state_.state == MrmState::MRM_SUCCEEDED) {
    // TODO(mkuri): operate MRC behavior
    // Do nothing
    return;
  }
  if (mrm_state_.state == MrmState::MRM_FAILED) {
    // Do nothing
    return;
  }
  RCLCPP_WARN(this->get_logger(), "invalid MRM state: %d", mrm_state_.state);
}

void MrmHandler::handleFailedRequest()
{
  using autoware_adapi_v1_msgs::msg::MrmState;

  if (requestMrmBehavior(MrmState::EMERGENCY_STOP, CALL)) {
    if (mrm_state_.state != MrmState::MRM_OPERATING) transitionTo(MrmState::MRM_OPERATING);
  } else {
    transitionTo(MrmState::MRM_FAILED);
  }
  mrm_state_.behavior = MrmState::EMERGENCY_STOP;
}

bool MrmHandler::requestMrmBehavior(
  const decltype(autoware_adapi_v1_msgs::msg::MrmState::behavior) & mrm_behavior,
  RequestType request_type) const
{
  using autoware_adapi_v1_msgs::msg::MrmState;

  bool operate = false;
  if (request_type == RequestType::CALL) {
    operate = true;
  } else if (request_type == RequestType::CANCEL) {
    operate = false;
  } else {
    RCLCPP_ERROR(this->get_logger(), "invalid request type: %d", request_type);
    return false;
  }
  const auto duration = std::chrono::duration<double, std::ratio<1>>(
    operate ? param_.timeout_call_mrm_behavior : param_.timeout_cancel_mrm_behavior);

  OperateMrmClient * client = nullptr;
  switch (mrm_behavior) {
    case MrmState::NONE:
      RCLCPP_DEBUG(this->get_logger(), "MRM behavior is None. Do nothing.");
      return true;
    case MrmState::PULL_OVER:
      client = &client_mrm_pull_over_;
      break;
    case MrmState::COMFORTABLE_STOP:
      client = &client_mrm_comfortable_stop_;
      break;
    case MrmState::EMERGENCY_STOP:
      client = &client_mrm_emergency_stop_;
      break;
    default:
      RCLCPP_ERROR(this->get_logger(), "invalid behavior: %d", mrm_behavior);
      return false;
  }

  auto request = std::make_shared<tier4_system_msgs::srv::OperateMrm::Request>();
  request->operate = operate;
  auto future = (*client)->async_send_request(std::move(request));
  if (!future.valid()) {
    RCLCPP_ERROR(
      this->get_logger(), operate ? "%s call was not sent." : "%s cancel was not sent.",
      behavior2string(mrm_behavior));
    return false;
  }

  // Island: the response is taken by checkMrmBehaviorResponses() on a later
  // tick instead of waiting here; README.md, "Deviations", says why.
  pending_mrm_requests_.push_back(
    PendingMrmRequest{
      std::move(future), this->now() + rclcpp::Duration::from_seconds(duration.count()),
      mrm_behavior, operate});
  return true;
}

void MrmHandler::checkMrmBehaviorResponses()
{
  using autoware_adapi_v1_msgs::msg::MrmState;

  bool emergency_stop_failed = false;
  bool other_failed = false;
  for (auto it = pending_mrm_requests_.begin(); it != pending_mrm_requests_.end();) {
    bool succeeded = false;
    if (it->future.is_ready()) {
      tier4_system_msgs::srv::OperateMrm::Response result;
      succeeded = it->future.future.try_take(result).ok() && result.response.success;
      if (succeeded) {
        RCLCPP_WARN(
          this->get_logger(), it->operate ? "%s is operated." : "%s is canceled.",
          behavior2string(it->behavior));
      } else {
        RCLCPP_ERROR(
          this->get_logger(), it->operate ? "%s failed to operate." : "%s failed to cancel.",
          behavior2string(it->behavior));
      }
    } else if (this->now() > it->deadline) {
      RCLCPP_ERROR(
        this->get_logger(), it->operate ? "%s call timed out." : "%s cancel timed out.",
        behavior2string(it->behavior));
    } else {
      ++it;
      continue;
    }
    if (!succeeded) {
      if (it->operate && it->behavior == MrmState::EMERGENCY_STOP) {
        emergency_stop_failed = true;
      } else {
        other_failed = true;
      }
    }
    it = pending_mrm_requests_.erase(it);
  }

  if (emergency_stop_failed) {
    transitionTo(MrmState::MRM_FAILED);
    mrm_state_.behavior = MrmState::EMERGENCY_STOP;
  } else if (other_failed) {
    handleFailedRequest();
  }
}

bool MrmHandler::isDataReady()
{
  if (!operation_mode_availability_) {
    RCLC_LOG_INFO_THROTTLE(
      this->get_logger(), 5000, "waiting for operation_mode_availability msg...");
    return false;
  }

  if (param_.use_pull_over && !isPullOverStatusAvailable()) {
    RCLC_LOG_INFO_THROTTLE(
      this->get_logger(), 5000, "waiting for mrm pull over to become available...");
    return false;
  }

  if (param_.use_comfortable_stop && !isComfortableStopStatusAvailable()) {
    RCLC_LOG_INFO_THROTTLE(
      this->get_logger(), 5000, "waiting for mrm comfortable stop to become available...");
    return false;
  }

  if (!isEmergencyStopStatusAvailable()) {
    RCLC_LOG_INFO_THROTTLE(
      this->get_logger(), 5000, "waiting for mrm emergency stop to become available...");
    return false;
  }

  return true;
}

void MrmHandler::checkOperationModeAvailabilityTimeout()
{
  if (
    availability_deadline_missed_ || (this->now() - stamp_operation_mode_availability_).seconds() >
                                       param_.timeout_operation_mode_availability) {
    is_operation_mode_availability_timeout = true;
    RCLC_LOG_WARN_THROTTLE(this->get_logger(), 1000, "operation_mode_availability is timeout");
  } else {
    is_operation_mode_availability_timeout = false;
  }
}

void MrmHandler::onTimer()
{
  if (!isDataReady()) {
    return;
  }

  // Check whether operation_mode_availability is timeout
  checkOperationModeAvailabilityTimeout();

  // Take the responses of earlier MRM requests
  checkMrmBehaviorResponses();

  // Update Emergency State
  updateMrmState();

  // Operate MRM
  operateMrm();

  // Publish
  publishMrmState();
  publishTurnIndicatorCmd();
  publishHazardCmd();
  publishGearCmd();
  publishEmergencyHolding();
}

void MrmHandler::transitionTo(const int new_state)
{
  using autoware_adapi_v1_msgs::msg::MrmState;

  const auto state2string = [](const int state) {
    if (state == MrmState::NORMAL) {
      return "NORMAL";
    }
    if (state == MrmState::MRM_OPERATING) {
      return "MRM_OPERATING";
    }
    if (state == MrmState::MRM_SUCCEEDED) {
      return "MRM_SUCCEEDED";
    }
    if (state == MrmState::MRM_FAILED) {
      return "MRM_FAILED";
    }

    const auto msg = "invalid state: " + std::to_string(state);
    throw std::runtime_error(msg);
  };

  RCLCPP_INFO(
    this->get_logger(), "MRM State changed: %s -> %s", state2string(mrm_state_.state),
    state2string(new_state));

  mrm_state_.state = new_state;
}

void MrmHandler::updateMrmState()
{
  using autoware_adapi_v1_msgs::msg::MrmState;
  using autoware_vehicle_msgs::msg::ControlModeReport;

  // Island: SAFE_STOP ends the MRM. The operator keeps its last order; I3
  // selects the stop mode's I5 over it. A request after SAFE_STOP is a new MRM.
  if (isMrmEnded()) {
    was_mrm_ended_ = true;
    if (mrm_state_.state != MrmState::MRM_SUCCEEDED) transitionTo(MrmState::MRM_SUCCEEDED);
    return;
  }
  if (was_mrm_ended_) {
    was_mrm_ended_ = false;
    if (isEmergency()) {
      transitionTo(MrmState::MRM_OPERATING);
      mrm_state_.behavior = MrmState::NONE;
      return;
    }
  }

  // Check emergency
  const bool is_emergency = isEmergency();

  // Send recovery events if is not an emergency
  if (!is_emergency) {
    if (mrm_state_.state != MrmState::NORMAL) transitionTo(MrmState::NORMAL);
    return;
  }

  // Get mode
  const bool is_control_mode_autonomous = isControlModeAutonomous();

  // State Machine
  switch (mrm_state_.state) {
    case MrmState::NORMAL:
      if (is_control_mode_autonomous) {
        transitionTo(MrmState::MRM_OPERATING);
      }
      return;

    case MrmState::MRM_OPERATING:
      if (!isStopped()) return;
      if (mrm_state_.behavior != MrmState::PULL_OVER) {
        transitionTo(MrmState::MRM_SUCCEEDED);
        return;
      }
      if (isArrivedAtGoal()) {
        transitionTo(MrmState::MRM_SUCCEEDED);
      }
      return;

    case MrmState::MRM_SUCCEEDED:
      if (mrm_state_.behavior != getCurrentMrmBehavior()) {
        transitionTo(MrmState::MRM_OPERATING);
      }
      return;
    case MrmState::MRM_FAILED:
      // Do nothing(only checking common recovery events)
      return;

    default: {
      const auto msg = "invalid state: " + std::to_string(mrm_state_.state);
      throw std::runtime_error(msg);
    }
  }
}

decltype(autoware_adapi_v1_msgs::msg::MrmState::behavior) MrmHandler::getCurrentMrmBehavior()
{
  using autoware_adapi_v1_msgs::msg::MrmState;
  using tier4_system_msgs::msg::OperationModeAvailability;

  if (isEmergencyStopRequested()) {
    return MrmState::EMERGENCY_STOP;
  }

  // State machine
  if (mrm_state_.behavior == MrmState::NONE) {
    if (is_operation_mode_availability_timeout) {
      return MrmState::EMERGENCY_STOP;
    }
    if (operation_mode_availability_->pull_over) {
      if (param_.use_pull_over) {
        return MrmState::PULL_OVER;
      }
    }
    if (operation_mode_availability_->comfortable_stop) {
      if (param_.use_comfortable_stop) {
        return MrmState::COMFORTABLE_STOP;
      }
    }
    if (!operation_mode_availability_->emergency_stop) {
      RCLCPP_WARN(this->get_logger(), "no mrm operation available: operate emergency_stop");
    }
    return MrmState::EMERGENCY_STOP;
  }
  if (mrm_state_.behavior == MrmState::PULL_OVER) {
    if (is_operation_mode_availability_timeout) {
      return MrmState::EMERGENCY_STOP;
    }
    if (operation_mode_availability_->pull_over) {
      if (param_.use_pull_over) {
        return MrmState::PULL_OVER;
      }
    }
    if (operation_mode_availability_->comfortable_stop) {
      if (param_.use_comfortable_stop) {
        return MrmState::COMFORTABLE_STOP;
      }
    }
    if (!operation_mode_availability_->emergency_stop) {
      RCLCPP_WARN(this->get_logger(), "no mrm operation available: operate emergency_stop");
    }
    return MrmState::EMERGENCY_STOP;
  }
  if (mrm_state_.behavior == MrmState::COMFORTABLE_STOP) {
    if (is_operation_mode_availability_timeout) {
      return MrmState::EMERGENCY_STOP;
    }
    if (isStopped() && operation_mode_availability_->pull_over) {
      if (param_.use_pull_over) {
        return MrmState::PULL_OVER;
      }
    }
    if (operation_mode_availability_->comfortable_stop) {
      if (param_.use_comfortable_stop) {
        return MrmState::COMFORTABLE_STOP;
      }
    }
    if (!operation_mode_availability_->emergency_stop) {
      RCLCPP_WARN(this->get_logger(), "no mrm operation available: operate emergency_stop");
    }
    return MrmState::EMERGENCY_STOP;
  }
  if (mrm_state_.behavior == MrmState::EMERGENCY_STOP) {
    if (is_operation_mode_availability_timeout) {
      return MrmState::EMERGENCY_STOP;
    }
    if (isStopped() && operation_mode_availability_->pull_over) {
      if (param_.use_pull_over) {
        return MrmState::PULL_OVER;
      }
    }
    if (!operation_mode_availability_->emergency_stop) {
      RCLCPP_WARN(this->get_logger(), "no mrm operation available: operate emergency_stop");
    }
    return MrmState::EMERGENCY_STOP;
  }

  return mrm_state_.behavior;
}

bool MrmHandler::isStopped()
{
  auto odom = sub_odom_.take_data();
  if (!odom) return false;
  constexpr auto th_stopped_velocity = 0.001;
  return (std::abs(odom->twist.twist.linear.x) < th_stopped_velocity);
}

bool MrmHandler::isEmergency()
{
  return !isAvailableCurrentOperationMode() || is_emergency_holding_ ||
         is_operation_mode_availability_timeout || isMrmRequested() || isMrmEnded();
}

bool MrmHandler::isControlModeAutonomous()
{
  using autoware_vehicle_msgs::msg::ControlModeReport;
  auto mode = sub_control_mode_.take_data();
  if (!mode) return false;
  return mode->mode == ControlModeReport::AUTONOMOUS;
}

bool MrmHandler::isPullOverStatusAvailable()
{
  auto status = sub_mrm_pull_over_status_.take_data();
  if (!status) return false;
  return status->state != tier4_system_msgs::msg::MrmBehaviorStatus::NOT_AVAILABLE;
}

bool MrmHandler::isComfortableStopStatusAvailable()
{
  auto status = sub_mrm_comfortable_stop_status_.take_data();
  if (!status) return false;
  return status->state != tier4_system_msgs::msg::MrmBehaviorStatus::NOT_AVAILABLE;
}

bool MrmHandler::isEmergencyStopStatusAvailable()
{
  auto status = sub_mrm_emergency_stop_status_.take_data();
  if (!status) return false;
  return status->state != tier4_system_msgs::msg::MrmBehaviorStatus::NOT_AVAILABLE;
}

bool MrmHandler::isArrivedAtGoal()
{
  using autoware_adapi_v1_msgs::msg::OperationModeState;
  const auto & state = operation_mode_state_;
  if (!state) return false;
  return state->mode == OperationModeState::STOP;
}

bool MrmHandler::isAvailableCurrentOperationMode()
{
  auto operation_mode = getCurrentOperationMode();
  switch (operation_mode) {
    case autoware_adapi_v1_msgs::msg::OperationModeState::UNKNOWN:
      return false;
    case autoware_adapi_v1_msgs::msg::OperationModeState::STOP:
      return operation_mode_availability_->stop;
    case autoware_adapi_v1_msgs::msg::OperationModeState::AUTONOMOUS:
      return operation_mode_availability_->autonomous;
    case autoware_adapi_v1_msgs::msg::OperationModeState::LOCAL:
      return operation_mode_availability_->local;
    case autoware_adapi_v1_msgs::msg::OperationModeState::REMOTE:
      return operation_mode_availability_->remote;
    default:
      RCLCPP_WARN(this->get_logger(), "invalid operation mode: %d", operation_mode);
      return false;
  }
}

decltype(autoware_adapi_v1_msgs::msg::OperationModeState::mode)
MrmHandler::getCurrentOperationMode()
{
  const auto & state = operation_mode_state_;
  if (!state) return autoware_adapi_v1_msgs::msg::OperationModeState::UNKNOWN;
  return state->mode;
}

}  // namespace autoware::mrm_handler
