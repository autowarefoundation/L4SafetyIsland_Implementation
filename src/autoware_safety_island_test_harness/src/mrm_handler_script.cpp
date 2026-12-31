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

#include "autoware/safety_island_test_harness/mrm_handler_script.hpp"

#include <chrono>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

namespace
{
// The Data IDs of the HPC interfaces the script publishes, as the bringup's
// launch/interfaces.contract.yaml states them.
constexpr std::uint16_t kOperationModeStateDataId = 0x0105;

// I7 acts once it has the emergency stop's status. The status starts this
// many input ticks after the operation mode state, which reaches I7 through
// its E2E companion frame and may take a dispatch longer: I7 must not read
// the mode as UNKNOWN (no operation mode available) at its first decision.
constexpr std::uint32_t kStatusLeadTicks = 3;

// Generous: a host run measures no timing (docs/testing.md); the bound only
// turns a missing reaction into a FAIL instead of a hang.
constexpr double kStartupTimeout = 10.0;
constexpr double kReactionTimeout = 1.0;
constexpr double kSettle = 0.2;
// Faster than the deployment publishes it, so that a short stall of a loaded
// host does not age the availability past I7's limit.
constexpr std::chrono::milliseconds kAvailabilityPeriod{2};
}  // namespace

using autoware_adapi_v1_msgs::msg::MrmState;
using autoware_adapi_v1_msgs::msg::OperationModeState;
using autoware_safety_island_msgs::msg::IslandMode;
using autoware_vehicle_msgs::msg::ControlModeReport;
using autoware_vehicle_msgs::msg::HazardLightsCommand;
using tier4_system_msgs::msg::MrmBehaviorStatus;
using tier4_system_msgs::msg::OperationModeAvailability;
using tier4_system_msgs::srv::OperateMrm;

MrmHandlerScript::MrmHandlerScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "mrm_handler_script")
{
  using std::placeholders::_1;
  using std::placeholders::_2;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  pub_availability_ =
    create_publisher<OperationModeAvailability>("/system/operation_mode/availability", 1);
  pub_island_mode_ = create_publisher<IslandMode>("/si/internal/island_mode", 1);
  pub_odometry_ = create_publisher<nav_msgs::msg::Odometry>("/si/ego/kinematic_state", 1);
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);
  pub_operation_mode_state_ = CompanionPublisher<OperationModeState>(
    *this, "/api/operation_mode/state", kOperationModeStateDataId);
  pub_emergency_status_ =
    create_publisher<MrmBehaviorStatus>("/system/mrm/emergency_stop/status", 1);
  sub_mrm_state_ = create_subscription<MrmState>(
    "/system/fail_safe/mrm_state", 1, std::bind(&MrmHandlerScript::onMrmState, this, _1));
  sub_hazard_ = create_subscription<HazardLightsCommand>(
    "/system/emergency/hazard_lights_cmd", 1, std::bind(&MrmHandlerScript::onHazard, this, _1));
  srv_operate_ = create_service<OperateMrm>(
    "/system/mrm/emergency_stop/operate", std::bind(&MrmHandlerScript::onOperate, this, _1, _2));
  timer_ =
    create_wall_timer(std::chrono::milliseconds(10), std::bind(&MrmHandlerScript::onTick, this));
  timer_availability_ =
    create_wall_timer(kAvailabilityPeriod, std::bind(&MrmHandlerScript::publishAvailability, this));

  step_start_ = now();
  std::printf("mrm_handler_script: started\n");
}

void MrmHandlerScript::onMrmState(const MrmState & msg)
{
  mrm_state_ = msg;
  have_mrm_state_ = true;
}

void MrmHandlerScript::onHazard(const HazardLightsCommand & msg)
{
  hazard_ = msg.command;
}

void MrmHandlerScript::onOperate(
  const OperateMrm::Request & request, OperateMrm::Response & response)
{
  operating_ = request.operate;
  have_operate_ = true;
  last_operate_ = request.operate;
  ++operate_calls_;
  response.response.success = true;
  std::printf(
    "mrm_handler_script: OperateMrm operate=%d (call %u)\n", request.operate ? 1 : 0,
    static_cast<unsigned>(operate_calls_));
}

void MrmHandlerScript::publishAvailability()
{
  if (finished_ || availability_silent_) {
    return;
  }
  OperationModeAvailability availability;
  availability.stamp = now();
  availability.stop = true;
  availability.autonomous = autonomous_available_;
  availability.local = true;
  availability.remote = true;
  availability.emergency_stop = true;
  availability.comfortable_stop = false;
  availability.pull_over = false;
  pub_availability_->publish(availability);
}

void MrmHandlerScript::publishInputs(const rclcpp::Time & now)
{
  IslandMode island_mode;
  island_mode.stamp = now;
  island_mode.mode = island_mode_;
  pub_island_mode_->publish(island_mode);

  nav_msgs::msg::Odometry odometry;
  odometry.header.stamp = now;
  odometry.twist.twist.linear.x = stopped_ ? 0.0 : 5.0;
  pub_odometry_->publish(odometry);

  ControlModeReport control_mode;
  control_mode.stamp = now;
  control_mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(control_mode);

  OperationModeState operation_mode;
  operation_mode.stamp = now;
  operation_mode.mode = OperationModeState::AUTONOMOUS;
  operation_mode.is_autoware_control_enabled = true;
  operation_mode.is_autonomous_mode_available = autonomous_available_;
  pub_operation_mode_state_.publish(operation_mode);

  if (input_ticks_ < kStatusLeadTicks) {
    ++input_ticks_;
    return;
  }
  MrmBehaviorStatus status;
  status.stamp = now;
  status.state = operating_ ? MrmBehaviorStatus::OPERATING : MrmBehaviorStatus::AVAILABLE;
  pub_emergency_status_->publish(status);
}

bool MrmHandlerScript::expectOperated(
  bool operate, std::uint16_t state, std::uint16_t behavior) const
{
  return have_operate_ && last_operate_ == operate && have_mrm_state_ &&
         mrm_state_.state == state && mrm_state_.behavior == behavior;
}

void MrmHandlerScript::advance(Step next, const rclcpp::Time & now)
{
  std::printf(
    "mrm_handler_script: step %u done after %.0f ms\n", static_cast<unsigned>(step_),
    (now - step_start_).seconds() * 1000.0);
  step_ = next;
  step_start_ = now;
}

void MrmHandlerScript::fail(const char * what)
{
  std::printf(
    "mrm_handler_script: FAIL at step %u: %s (operate calls %u, mrm_state %u/%u, hazard %u)\n",
    static_cast<unsigned>(step_), what, static_cast<unsigned>(operate_calls_),
    static_cast<unsigned>(mrm_state_.state), static_cast<unsigned>(mrm_state_.behavior),
    static_cast<unsigned>(hazard_));
  finished_ = true;
}

void MrmHandlerScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  const double elapsed = (now - step_start_).seconds();
  publishInputs(now);

  switch (step_) {
    case Step::Nominal:
      if (have_mrm_state_ && mrm_state_.state == MrmState::NORMAL && elapsed > kSettle) {
        if (have_operate_) {
          fail("OperateMrm called while nominal");
          return;
        }
        autonomous_available_ = false;
        advance(Step::Unavailable, now);
      } else if (elapsed > kStartupTimeout) {
        fail("mrm_handler never reported NORMAL");
      }
      return;

    case Step::Unavailable:
      if (
        expectOperated(true, MrmState::MRM_OPERATING, MrmState::EMERGENCY_STOP) &&
        hazard_ == HazardLightsCommand::ENABLE) {
        autonomous_available_ = true;
        advance(Step::Recovered, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no emergency stop after the availability dropped autonomous");
      }
      return;

    case Step::Recovered:
      if (expectOperated(false, MrmState::NORMAL, MrmState::NONE)) {
        availability_silent_ = true;
        advance(Step::Silent, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no cancel after the availability recovered");
      }
      return;

    case Step::Silent:
      if (expectOperated(true, MrmState::MRM_OPERATING, MrmState::EMERGENCY_STOP)) {
        availability_silent_ = false;
        advance(Step::Resumed, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no emergency stop after the availability went silent");
      }
      return;

    case Step::Resumed:
      if (expectOperated(false, MrmState::NORMAL, MrmState::NONE)) {
        island_mode_ = IslandMode::MODE_EMERGENCY_STOP;
        advance(Step::IslandEmergencyStop, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no cancel after the availability resumed");
      }
      return;

    case Step::IslandEmergencyStop:
      if (expectOperated(true, MrmState::MRM_OPERATING, MrmState::EMERGENCY_STOP)) {
        stopped_ = true;
        island_mode_ = IslandMode::MODE_SAFE_STOP;
        operate_calls_before_ = operate_calls_;
        advance(Step::SafeStop, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no emergency stop on the island's EMERGENCY_STOP mode");
      }
      return;

    case Step::SafeStop:
      if (operate_calls_ != operate_calls_before_) {
        fail("OperateMrm called in SAFE_STOP");
        return;
      }
      if (
        expectOperated(true, MrmState::MRM_SUCCEEDED, MrmState::EMERGENCY_STOP) &&
        hazard_ == HazardLightsCommand::ENABLE && elapsed > kSettle) {
        island_mode_ = IslandMode::MODE_EMERGENCY_STOP;
        advance(Step::NewEmergencyStop, now);
      } else if (elapsed > kReactionTimeout) {
        fail("MRM state not SUCCEEDED in SAFE_STOP");
      }
      return;

    case Step::NewEmergencyStop:
      if (
        operate_calls_ > operate_calls_before_ && last_operate_ && have_mrm_state_ &&
        mrm_state_.behavior == MrmState::EMERGENCY_STOP) {
        advance(Step::Done, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no emergency stop on a new EMERGENCY_STOP after SAFE_STOP");
      }
      return;

    case Step::Done:
      std::printf(
        "mrm_handler_script: PASS (%u OperateMrm calls)\n", static_cast<unsigned>(operate_calls_));
      finished_ = true;
      return;
  }
}

}  // namespace autoware::safety_island_test_harness
