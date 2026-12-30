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

#include "autoware/safety_island_test_harness/safe_stop_park_script.hpp"

#include <autoware_command_mode_types/modes.hpp>

#include <cstdio>
#include <functional>
#include <memory>
#include <utility>

namespace autoware::safety_island_test_harness
{

namespace
{
// The Data IDs of the HPC interfaces the script publishes, as the bringup's
// launch/interfaces.contract.yaml states them.
constexpr std::uint16_t kOperationModeStateDataId = 0x0105;
constexpr std::uint16_t kOddStatusDataId = 0x02;

namespace modes = autoware::command_mode_types::modes;

// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang. Counted in the
// script's 10 ms ticks.
constexpr std::uint32_t kStartupTicks = 1000;
constexpr std::uint32_t kStepTicks = 500;
// A decided mode must hold this long before a step passes.
constexpr std::uint32_t kStableTicks = 10;
// Script ticks the vehicle moves before the blackout verdict.
constexpr std::uint32_t kVerdictDelayTicks = 20;
// Script ticks gear P must hold before the run passes.
constexpr std::uint32_t kHoldTicks = 30;
// Autoware's vehicle_stop_duration_ (stop_mode_operator.hpp), not a parameter.
constexpr double kStopDuration = 1.0;
// FaultCode (si_core::fault_code).
constexpr std::uint32_t kSensingBlackout = 6;
}  // namespace

using autoware_adapi_v1_msgs::msg::MrmState;
using autoware_adapi_v1_msgs::msg::OperationModeState;
using autoware_safety_island_msgs::msg::FaultVerdict;
using autoware_safety_island_msgs::msg::IslandMode;
using autoware_safety_island_msgs::msg::OddStatus;
using autoware_system_msgs::srv::ChangeOperationMode;
using autoware_vehicle_msgs::msg::ControlModeReport;
using autoware_vehicle_msgs::msg::GearCommand;
using autoware_vehicle_msgs::msg::SteeringReport;
using autoware_vehicle_msgs::msg::VelocityReport;
using autoware_vehicle_msgs::srv::ControlModeCommand;
using tier4_system_msgs::msg::CommandModeStatus;
using tier4_system_msgs::msg::ModeChangeAvailable;
using tier4_system_msgs::msg::OperationModeAvailability;

namespace
{
const char * name(const std::uint8_t step)
{
  switch (step) {
    case 1:
      return "engage";
    case 2:
      return "autonomous";
    case 3:
      return "BLACKOUT, braking";
    case 4:
      return "standstill";
    default:
      return "startup";
  }
}
}  // namespace

SafeStopParkScript::SafeStopParkScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "safe_stop_park_script")
{
  using std::placeholders::_1;
  using std::placeholders::_2;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  pub_verdict_ = create_publisher<FaultVerdict>("/si/internal/fault_verdict", 1);
  pub_odd_status_ = CompanionPublisher<OddStatus>(*this, "/si/in/odd_status", kOddStatusDataId);
  pub_velocity_ = create_publisher<VelocityReport>("/vehicle/status/velocity_status", 1);
  pub_steering_ = create_publisher<SteeringReport>("/vehicle/status/steering_status", 1);
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);
  pub_kinematic_state_ = create_publisher<nav_msgs::msg::Odometry>("/si/ego/kinematic_state", 1);
  pub_acceleration_ =
    create_publisher<geometry_msgs::msg::AccelWithCovarianceStamped>("/si/ego/acceleration", 1);
  pub_availability_ =
    create_publisher<OperationModeAvailability>("/system/operation_mode/availability", 1);
  pub_operation_mode_state_ = CompanionPublisher<OperationModeState>(
    *this, "/api/operation_mode/state", kOperationModeStateDataId);
  pub_transition_available_ =
    create_publisher<ModeChangeAvailable>("/system/command_mode/transition/available", 1);
  pub_transition_completed_ =
    create_publisher<ModeChangeAvailable>("/system/command_mode/transition/completed", 1);
  sub_island_mode_ = create_subscription<IslandMode>(
    "/si/internal/island_mode", 10, std::bind(&SafeStopParkScript::onIslandMode, this, _1));
  // I2's decision as I3 reports it: the requested mode in I3's periodic
  // status (I2 sends a request only when the decision changes).
  sub_command_mode_ = create_subscription<CommandModeStatus>(
    "/si/internal/command_mode_status", 10,
    std::bind(&SafeStopParkScript::onCommandModeStatus, this, _1));
  sub_gear_ = create_subscription<GearCommand>(
    "/si/command/gear_cmd", 10, std::bind(&SafeStopParkScript::onGear, this, _1));
  sub_mrm_state_ = create_subscription<MrmState>(
    "/system/fail_safe/mrm_state", 10, std::bind(&SafeStopParkScript::onMrmState, this, _1));
  srv_control_mode_ = create_service<ControlModeCommand>(
    "/control/control_mode_request",
    std::bind(&SafeStopParkScript::onControlModeRequest, this, _1, _2));
  client_operation_mode_ = create_client<ChangeOperationMode>(
    "/system/operation_mode/change_operation_mode", rclcpp::ServicesQoS());
  timer_ =
    create_wall_timer(std::chrono::milliseconds(10), std::bind(&SafeStopParkScript::onTick, this));

  step_start_ = now();
  std::printf("safe_stop_park_script: started\n");
}

void SafeStopParkScript::onIslandMode(const IslandMode & msg)
{
  if (finished_) {
    return;
  }
  mode_ = msg.mode;
  if (step_ == Step::Stopped && msg.mode == IslandMode::MODE_SAFE_STOP && !safe_stop_at_) {
    safe_stop_at_ = rclcpp::Time(msg.stamp);
  }
}

void SafeStopParkScript::onCommandModeStatus(const CommandModeStatus & msg)
{
  if (finished_) {
    return;
  }
  ++statuses_;
  last_status_.clear();
  for (const auto & item : msg.items) {
    last_status_ += std::to_string(item.mode) + (item.request ? ":R" : ":-") +
                    (item.command_selected ? "S " : "- ");
  }
  for (const auto & item : msg.items) {
    if (!item.request) {
      continue;
    }
    if (!decided_ || *decided_ != item.mode) {
      decided_ = item.mode;
      decided_since_ = step_ticks_;
    }
    return;
  }
}

void SafeStopParkScript::onGear(const GearCommand & msg)
{
  if (finished_) {
    return;
  }
  ++gears_;
  const bool park = msg.command == GearCommand::PARK;
  if (step_ != Step::Stopped) {
    if (park && step_ != Step::Startup) {
      fail("gear P before SAFE_STOP");
    }
    return;
  }
  if (park && !park_delay_) {
    if (!safe_stop_at_) {
      fail("gear P before N3 reached SAFE_STOP");
      return;
    }
    park_delay_ = (rclcpp::Time(msg.stamp) - step_start_).seconds();
    if (*park_delay_ < kStopDuration - 1e-3) {
      fail("gear P before the standstill was held");
    }
  } else if (!park && park_delay_) {
    fail("gear P dropped in SAFE_STOP");
  }
}

void SafeStopParkScript::onMrmState(const MrmState & msg)
{
  if (!finished_) {
    mrm_state_ = msg.state;
  }
}

void SafeStopParkScript::onControlModeRequest(
  const ControlModeCommand::Request & request, ControlModeCommand::Response & response)
{
  response.success = request.mode == ControlModeCommand::Request::AUTONOMOUS;
}

void SafeStopParkScript::publishInputs(const rclcpp::Time & now)
{
  // N8 repeats its latched verdict every cycle.
  FaultVerdict verdict;
  verdict.stamp = now;
  verdict.severity = severity_;
  verdict.fault_code = fault_code_;
  pub_verdict_->publish(verdict);

  OddStatus odd;
  odd.stamp = now;
  odd.geofence_valid = engaged_;
  pub_odd_status_.publish(odd);

  VelocityReport velocity;
  velocity.header.stamp = now;
  velocity.longitudinal_velocity = static_cast<float>(velocity_);
  pub_velocity_->publish(velocity);

  SteeringReport steering;
  steering.stamp = now;
  pub_steering_->publish(steering);

  ControlModeReport control_mode;
  control_mode.stamp = now;
  control_mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(control_mode);

  nav_msgs::msg::Odometry odometry;
  odometry.header.stamp = now;
  odometry.twist.twist.linear.x = velocity_;
  pub_kinematic_state_->publish(odometry);

  geometry_msgs::msg::AccelWithCovarianceStamped acceleration;
  acceleration.header.stamp = now;
  pub_acceleration_->publish(acceleration);

  OperationModeAvailability availability;
  availability.stamp = now;
  availability.stop = true;
  availability.autonomous = true;
  availability.local = true;
  availability.remote = true;
  availability.emergency_stop = true;
  availability.comfortable_stop = false;
  availability.pull_over = false;
  pub_availability_->publish(availability);

  OperationModeState operation_mode;
  operation_mode.stamp = now;
  operation_mode.mode = step_ == Step::Startup || step_ == Step::Engage
                          ? OperationModeState::STOP
                          : OperationModeState::AUTONOMOUS;
  operation_mode.is_autoware_control_enabled = true;
  pub_operation_mode_state_.publish(operation_mode);

  ModeChangeAvailable transition;
  transition.stamp = now;
  transition.available = true;
  pub_transition_available_->publish(transition);
  pub_transition_completed_->publish(transition);
}

void SafeStopParkScript::enter(const Step step, const rclcpp::Time & now)
{
  step_ = step;
  step_start_ = now;
  step_ticks_ = 0;
  decided_since_ = 0;
  gears_ = 0;
  switch (step) {
    case Step::Engage:
      engaged_ = true;
      break;
    case Step::Blackout:
      velocity_ = 3.0;
      break;
    case Step::Stopped:
      velocity_ = 0.0;
      break;
    default:
      break;
  }
}

void SafeStopParkScript::fail(const char * what)
{
  std::printf(
    "safe_stop_park_script: FAIL at step %s: %s (island mode %u, decided %u, MRM state %u, "
    "%u gears, %u I3 statuses, last [%s])\n",
    name(static_cast<std::uint8_t>(step_)), what, static_cast<unsigned>(mode_),
    static_cast<unsigned>(decided_.value_or(0)), static_cast<unsigned>(mrm_state_), gears_,
    statuses_, last_status_.c_str());
  finished_ = true;
}

void SafeStopParkScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  ++step_ticks_;
  const bool settled = decided_ && step_ticks_ - decided_since_ >= kStableTicks;

  switch (step_) {
    case Step::Startup:
      if (mode_ == IslandMode::MODE_STANDBY && decided_ && gears_ > 0) {
        std::printf("safe_stop_park_script: N3 in STANDBY, I2 deciding, I1 commanding\n");
        enter(Step::Engage, now);
      } else if (step_ticks_ > kStartupTicks) {
        fail("N3 never reached STANDBY with I2 deciding and I1 commanding");
        return;
      }
      break;

    case Step::Engage:
      // The HPC declares a valid domain, then requests the autonomous mode.
      // I2's decision is what counts; its reply to the request is checked
      // only when it arrives.
      if (change_sent_ && settled && *decided_ == modes::autonomous) {
        std::printf("safe_stop_park_script: ADS_ACTIVE, I2 decides autonomous\n");
        enter(Step::Autonomous, now);
      } else if (!change_sent_) {
        if (mode_ == IslandMode::MODE_ADS_ACTIVE) {
          auto request = std::make_shared<ChangeOperationMode::Request>();
          request->mode = ChangeOperationMode::Request::AUTONOMOUS;
          auto future = client_operation_mode_->async_send_request(std::move(request));
          if (future.valid()) {
            pending_change_.emplace(std::move(future));
            change_sent_ = true;
          }
        }
      } else if (pending_change_) {
        if (pending_change_->is_ready()) {
          ChangeOperationMode::Response response;
          const bool taken = pending_change_->future.try_take(response).ok();
          std::printf(
            "safe_stop_park_script: I2's reply to the autonomous request: %s\n",
            !taken                    ? "not taken"
            : response.status.success ? "accepted"
                                      : "refused");
          pending_change_.reset();
        }
      }
      if (step_ != Step::Engage) {
        break;
      }
      if (step_ticks_ > kStepTicks) {
        fail("I2 never decided the autonomous mode");
        return;
      }
      break;

    case Step::Autonomous:
      if (step_ticks_ >= kVerdictDelayTicks) {
        enter(Step::Blackout, now);
      }
      break;

    case Step::Blackout:
      if (step_ticks_ == kVerdictDelayTicks) {
        severity_ = FaultVerdict::SEVERITY_BLACKOUT;
        fault_code_ = kSensingBlackout;
      }
      if (
        step_ticks_ > kVerdictDelayTicks && mode_ == IslandMode::MODE_EMERGENCY_STOP && settled &&
        *decided_ == modes::emergency_stop) {
        std::printf("safe_stop_park_script: EMERGENCY_STOP, I2 decides the emergency stop\n");
        enter(Step::Stopped, now);
      } else if (step_ticks_ > kVerdictDelayTicks + kStepTicks) {
        fail("no EMERGENCY_STOP with I2 deciding the emergency stop");
        return;
      }
      break;

    case Step::Stopped:
      if (
        safe_stop_at_ && park_delay_ && settled && *decided_ == modes::stop &&
        mrm_state_ == MrmState::MRM_SUCCEEDED &&
        (now - step_start_).seconds() >= *park_delay_ + kHoldTicks * 0.01) {
        std::printf(
          "safe_stop_park_script: SAFE_STOP, I2 decides the stop mode, gear P %.0f ms after "
          "standstill, MRM SUCCEEDED\n",
          *park_delay_ * 1000.0);
        step_ = Step::Done;
        std::printf("safe_stop_park_script: PASS\n");
        finished_ = true;
        return;
      }
      if (step_ticks_ > kStepTicks) {
        fail(
          !safe_stop_at_                          ? "N3 never reached SAFE_STOP"
          : !decided_ || *decided_ != modes::stop ? "I2 never decided the stop mode"
          : !park_delay_                          ? "no gear P in SAFE_STOP at standstill"
                                                  : "I7 never reported the MRM as SUCCEEDED");
        return;
      }
      break;

    default:
      break;
  }
  publishInputs(now);
}

}  // namespace autoware::safety_island_test_harness
