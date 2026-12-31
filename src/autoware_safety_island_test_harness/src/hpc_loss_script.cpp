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

#include "autoware/safety_island_test_harness/hpc_loss_script.hpp"

#include <chrono>
#include <cmath>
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
constexpr std::uint16_t kHeartbeatDataId = 0x03;
constexpr std::uint16_t kCapabilityDataId = 0x01;

// A stamp further than this from the script's clock is not ROS time
// (a monotonic clock since boot reads years off).
constexpr double kStampSlack = 1.0;
// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kStartupTimeout = 10.0;
constexpr double kQuietTimeout = 20.0;
constexpr double kReactionTimeout = 1.0;
// How many P0 cycles in a row, without a stall, I7 must stay quiet.
constexpr std::uint32_t kQuietCycles = 100;
// The script, N2 and I7 share one executor thread, so a stall of the host
// ages every input of N2 and I7 at once, and both then rightly react. The
// script sees the same stall as a gap between two availability messages:
// the bound is between the 10 ms period and I7's 20 ms limit. A reaction
// within kStallCycles of a gap is the stall's; any other one fails the test.
constexpr double kStallGap = 0.015;
constexpr std::uint32_t kStallCycles = 10;
// hpc_loss, design V1.0 section 9.2, in P0 cycles after the last heartbeat:
// the first miss (1), detection (3) and decision (2).
constexpr std::uint32_t kReactionCycles = 6;
// Tells another clock from a late message; it judges no latency.
constexpr double kStampTolerance = 1.0;
// The capability vector is a 10 Hz signal (design V1.0 section 8.1).
constexpr std::uint32_t kCapabilityTicks = 10;
}  // namespace

using autoware_adapi_v1_msgs::msg::MrmState;
using autoware_adapi_v1_msgs::msg::OperationModeState;
using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_safety_island_msgs::msg::HpcCapability;
using autoware_safety_island_msgs::msg::HpcHeartbeat;
using autoware_safety_island_msgs::msg::IslandMode;
using autoware_vehicle_msgs::msg::ControlModeReport;
using tier4_system_msgs::msg::MrmBehaviorStatus;
using tier4_system_msgs::msg::OperationModeAvailability;
using tier4_system_msgs::srv::OperateMrm;

HpcLossScript::HpcLossScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "hpc_loss_script"), cycles_since_stall_(kStallCycles)
{
  using std::placeholders::_1;
  using std::placeholders::_2;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  pub_heartbeat_ = CompanionPublisher<HpcHeartbeat>(*this, "/si/in/heartbeat", kHeartbeatDataId);
  pub_capability_ =
    CompanionPublisher<HpcCapability>(*this, "/si/in/capability", kCapabilityDataId);
  pub_island_mode_ = create_publisher<IslandMode>("/si/internal/island_mode", 1);
  pub_odometry_ = create_publisher<nav_msgs::msg::Odometry>("/si/ego/kinematic_state", 1);
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);
  pub_operation_mode_state_ = CompanionPublisher<OperationModeState>(
    *this, "/api/operation_mode/state", kOperationModeStateDataId);
  pub_emergency_status_ =
    create_publisher<MrmBehaviorStatus>("/system/mrm/emergency_stop/status", 1);
  sub_availability_ = create_subscription<OperationModeAvailability>(
    "/system/operation_mode/availability", 1, std::bind(&HpcLossScript::onAvailability, this, _1));
  sub_fault_ = create_subscription<FaultEvent>(
    "/si/internal/fault_event", 1, std::bind(&HpcLossScript::onFault, this, _1));
  sub_mrm_state_ = create_subscription<MrmState>(
    "/system/fail_safe/mrm_state", 1, std::bind(&HpcLossScript::onMrmState, this, _1));
  srv_operate_ = create_service<OperateMrm>(
    "/system/mrm/emergency_stop/operate", std::bind(&HpcLossScript::onOperate, this, _1, _2));
  timer_ =
    create_wall_timer(std::chrono::milliseconds(10), std::bind(&HpcLossScript::onTick, this));

  step_start_ = now();
  std::printf("hpc_loss_script: started\n");
}

void HpcLossScript::onAvailability(const OperationModeAvailability & msg)
{
  const rclcpp::Time now = this->now();
  if (have_availability_ && (now - availability_arrival_).seconds() > kStallGap) {
    cycles_since_stall_ = 0;
    quiet_cycles_ = 0;
    ++stalls_;
  } else {
    ++cycles_since_stall_;
  }
  if (
    !msg.stop || !msg.emergency_stop || msg.local || msg.remote || msg.comfortable_stop ||
    msg.pull_over) {
    fail("N2 offers a mode the island does not have, or not one it has");
  }
  if (std::fabs((now - rclcpp::Time(msg.stamp)).seconds()) > kStampTolerance) {
    fail("the availability is not stamped with ROS time");
  }
  if (msg.autonomous && !hpc_up_) {
    fail("N2 offers autonomous with the HPC never seen");
  }
  if (autonomous_ && !msg.autonomous) {
    loss_stamp_ = msg.stamp;
  }
  have_availability_ = true;
  autonomous_ = msg.autonomous;
  availability_arrival_ = now;
  ++cycles_;
  ++cycles_since_heartbeat_;
  ++quiet_cycles_;
}

void HpcLossScript::onFault(const FaultEvent & msg)
{
  if (finished_) {
    return;
  }
  if (std::abs((now() - rclcpp::Time(msg.stamp)).seconds()) > kStampSlack) {
    fail("N2's FaultEvent's stamp is not ROS time");
    return;
  }
  fault_code_ = msg.code;
  fault_stamp_ = msg.stamp;
  have_fault_ = true;
}

void HpcLossScript::onMrmState(const MrmState & msg)
{
  mrm_state_ = msg;
  have_mrm_state_ = true;
}

void HpcLossScript::onOperate(const OperateMrm::Request & request, OperateMrm::Response & response)
{
  operating_ = request.operate;
  ++operate_calls_;
  call_cycles_ = cycles_since_heartbeat_;
  autonomous_at_call_ = autonomous_;
  response.response.success = true;
  std::printf(
    "hpc_loss_script: OperateMrm operate=%d (call %u)\n", request.operate ? 1 : 0,
    static_cast<unsigned>(operate_calls_));
}

void HpcLossScript::publishHpc(const rclcpp::Time & now)
{
  if (heartbeat_up_) {
    HpcHeartbeat heartbeat;
    heartbeat.stamp = now;
    heartbeat.sequence = ++sequence_;
    heartbeat.self_test = HpcHeartbeat::SELF_TEST_PASS;
    pub_heartbeat_.publish(heartbeat);
    cycles_since_heartbeat_ = 0;
  }
  if (hpc_up_ && ticks_ % kCapabilityTicks == 0) {
    HpcCapability capability;
    capability.stamp = now;
    capability.perception_ok = true;
    capability.localization_ok = true;
    capability.planning_ok = true;
    capability.confidence_floor = 1.0F;
    capability.self_test = HpcCapability::SELF_TEST_PASS;
    pub_capability_.publish(capability);
  }
}

void HpcLossScript::publishInputs(const rclcpp::Time & now)
{
  IslandMode island_mode;
  island_mode.stamp = now;
  island_mode.mode = island_mode_;
  pub_island_mode_->publish(island_mode);

  nav_msgs::msg::Odometry odometry;
  odometry.header.stamp = now;
  odometry.twist.twist.linear.x = 5.0;
  pub_odometry_->publish(odometry);

  ControlModeReport control_mode;
  control_mode.stamp = now;
  control_mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(control_mode);

  OperationModeState operation_mode;
  operation_mode.stamp = now;
  operation_mode.mode = operation_mode_;
  operation_mode.is_autoware_control_enabled = true;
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

// True once I7 stayed quiet for `cycles` cycles in a row: NORMAL, no call,
// and N2 offering `autonomous` as given. A stall starts the count again; a
// reaction that no stall explains fails the test.
bool HpcLossScript::quietFor(std::uint32_t cycles, bool autonomous)
{
  if (!have_mrm_state_) {
    return false;
  }
  const bool quiet = mrm_state_.state == MrmState::NORMAL && !operating_ &&
                     operate_calls_ == calls_at_quiet_start_ && autonomous_ == autonomous;
  if (quiet) {
    quiet_ = true;
    return quiet_cycles_ >= cycles;
  }
  if (quiet_ && cycles_since_stall_ >= kStallCycles) {
    fail("a reaction while nothing was wrong");
  }
  quiet_ = false;
  quiet_cycles_ = 0;
  if (!operating_) {
    calls_at_quiet_start_ = operate_calls_;
  }
  return false;
}

bool HpcLossScript::stopped() const
{
  return operating_ && mrm_state_.state == MrmState::MRM_OPERATING &&
         mrm_state_.behavior == MrmState::EMERGENCY_STOP;
}

bool HpcLossScript::canceled() const
{
  return !operating_ && mrm_state_.state == MrmState::NORMAL &&
         mrm_state_.behavior == MrmState::NONE;
}

void HpcLossScript::advance(Step next, const rclcpp::Time & now)
{
  std::printf(
    "hpc_loss_script: step %u done after %.0f ms\n", static_cast<unsigned>(step_),
    (now - step_start_).seconds() * 1000.0);
  step_ = next;
  step_start_ = now;
  calls_at_quiet_start_ = operate_calls_;
  quiet_ = true;
  quiet_cycles_ = 0;
}

void HpcLossScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf(
    "hpc_loss_script: FAIL at step %u: %s (autonomous %d, operate calls %u, mrm_state %u/%u, "
    "%u stalls)\n",
    static_cast<unsigned>(step_), what, autonomous_ ? 1 : 0, static_cast<unsigned>(operate_calls_),
    static_cast<unsigned>(mrm_state_.state), static_cast<unsigned>(mrm_state_.behavior),
    static_cast<unsigned>(stalls_));
  finished_ = true;
}

void HpcLossScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  const double elapsed = (now - step_start_).seconds();
  publishHpc(now);
  publishInputs(now);
  ++ticks_;

  switch (step_) {
    // The HPC is never seen: N2 publishes all the same, without autonomous.
    // In the stop mode that is no emergency.
    case Step::NeverSeenStopped:
      if (quietFor(kQuietCycles, false)) {
        island_mode_ = IslandMode::MODE_EMERGENCY_STOP;
        advance(Step::NeverSeenIslandStop, now);
      } else if (elapsed > kQuietTimeout) {
        fail("I7 was never quiet in the stop mode");
      }
      return;

    // I7 acts on N3's request (B4) without any HPC.
    case Step::NeverSeenIslandStop:
      if (stopped()) {
        island_mode_ = IslandMode::MODE_STANDBY;
        advance(Step::NeverSeenCancel, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no emergency stop on the island's EMERGENCY_STOP mode");
      }
      return;

    case Step::NeverSeenCancel:
      if (canceled()) {
        operation_mode_ = OperationModeState::AUTONOMOUS;
        advance(Step::NeverSeenAutonomous, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no cancel after the island's request ended");
      }
      return;

    // The autonomous mode without an HPC is an emergency.
    case Step::NeverSeenAutonomous:
      if (stopped()) {
        if (have_fault_) {
          fail("N2 reported a fault for an HPC it never saw");
          return;
        }
        hpc_up_ = true;
        heartbeat_up_ = true;
        ticks_ = 0;
        advance(Step::Qualifying, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no emergency stop in the autonomous mode with the HPC never seen");
      }
      return;

    case Step::Qualifying:
      if (autonomous_ && canceled()) {
        advance(Step::Nominal, now);
      } else if (elapsed > kStartupTimeout) {
        fail("no cancel after the HPC came up");
      }
      return;

    case Step::Nominal:
      if (quietFor(kQuietCycles, true)) {
        have_fault_ = false;
        heartbeat_up_ = false;
        advance(Step::HeartbeatStopped, now);
      } else if (elapsed > kQuietTimeout) {
        fail("I7 was never quiet with the HPC healthy");
      }
      return;

    case Step::HeartbeatStopped:
      if (stopped() && !autonomous_ && have_fault_) {
        if (call_cycles_ > kReactionCycles) {
          fail("the emergency stop came later than the hpc_loss budget, in P0 cycles");
          return;
        }
        if (autonomous_at_call_ && cycles_since_stall_ >= kStallCycles) {
          fail("I7 called the emergency stop before N2 withdrew autonomous");
          return;
        }
        if (
          fault_code_ != FaultEvent::CODE_HPC_LIVENESS_LOST ||
          fault_stamp_.sec != loss_stamp_.sec || fault_stamp_.nanosec != loss_stamp_.nanosec) {
          fail("the fault and the withdrawal of autonomous are not of one N2 cycle");
          return;
        }
        std::printf(
          "hpc_loss_script: OperateMrm %u cycles after the last heartbeat\n",
          static_cast<unsigned>(call_cycles_));
        advance(Step::Done, now);
      } else if (elapsed > kReactionTimeout) {
        fail("no emergency stop after the heartbeat stopped");
      }
      return;

    case Step::Done:
      std::printf(
        "hpc_loss_script: PASS (%u OperateMrm calls, %u stalls)\n",
        static_cast<unsigned>(operate_calls_), static_cast<unsigned>(stalls_));
      finished_ = true;
      return;
  }
}

}  // namespace autoware::safety_island_test_harness
