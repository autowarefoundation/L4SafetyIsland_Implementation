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

#include "autoware/safety_island_test_harness/command_mode_decider_script.hpp"

#include <autoware_command_mode_types/modes.hpp>

#include <chrono>
#include <cstdio>
#include <functional>
#include <memory>
#include <utility>

namespace autoware::safety_island_test_harness
{

namespace
{
namespace modes = autoware::command_mode_types::modes;

// Counted in the script's 10 ms ticks: a stall of the host stops the script
// with the decider and adds no count. Generous: a host run measures no timing
// (docs/testing.md); the bound only turns a missing decision into a FAIL.
constexpr std::uint32_t kStartupTicks = 1000;
constexpr std::uint32_t kRowTicks = 100;
// A decision must hold this long before the row passes, so that a wrong
// decision on the way to the right one is seen.
constexpr std::uint32_t kStableTicks = 5;
// The decider drops an availability older than 1 s; then it has no mode.
constexpr std::uint32_t kSilentTicks = 300;

constexpr std::uint16_t S = modes::stop;
constexpr std::uint16_t A = modes::autonomous;
constexpr std::uint16_t E = modes::emergency_stop;

// The expected decision per island mode (rows, IslandMode.mode) and fault
// severity (columns: NONE, DEGRADE, HPC_LOST, BLACKOUT), from the decision
// table of autoware_command_mode_decider README.md and the rank order of
// design V1.0 section 10.4: the requested operation mode if the row admits
// it, else the emergency stop, which every row admits.
constexpr std::array<std::array<std::uint16_t, 4>, 11> kStopRequested = {{
  {S, S, S, E},  // BOOT
  {S, S, S, E},  // SELF_TEST
  {S, S, S, E},  // STANDBY
  {S, S, E, E},  // ADS_ACTIVE
  {S, S, E, E},  // DEGRADED
  {E, E, E, E},  // LANE_KEEP_HOLD
  {E, E, E, E},  // MRM_PREPARE
  {E, E, E, E},  // MRM_EXECUTE
  {E, E, E, E},  // MRM_COMPLETE
  {E, E, E, E},  // EMERGENCY_STOP
  {S, S, S, S},  // SAFE_STOP
}};
constexpr std::array<std::array<std::uint16_t, 4>, 11> kAutonomousRequested = {{
  {E, E, E, E},  // BOOT
  {E, E, E, E},  // SELF_TEST
  {E, E, E, E},  // STANDBY
  {A, A, E, E},  // ADS_ACTIVE
  {A, A, E, E},  // DEGRADED
  {E, E, E, E},  // LANE_KEEP_HOLD
  {E, E, E, E},  // MRM_PREPARE
  {E, E, E, E},  // MRM_EXECUTE
  {E, E, E, E},  // MRM_COMPLETE
  {E, E, E, E},  // EMERGENCY_STOP
  {E, E, E, E},  // SAFE_STOP
}};

// The modes I3 reports a status for; manual is the decider's own.
constexpr std::array<std::uint16_t, 7> kSwitcherModes = {
  modes::stop,           modes::autonomous,       modes::local,     modes::remote,
  modes::emergency_stop, modes::comfortable_stop, modes::pull_over,
};

// Design V1.0 section 10.4: 1 nominal, 2 external (the requested operation
// mode), 3 fallback, 4 emergency stop, 5 the gate's built-in stop (no mode).
int rank(std::uint16_t mode)
{
  switch (mode) {
    case modes::stop:
    case modes::autonomous:
    case modes::local:
    case modes::remote:
      return 1;
    case modes::pull_over:
    case modes::comfortable_stop:
      return 3;
    case modes::emergency_stop:
      return 4;
    default:
      return 5;
  }
}
}  // namespace

using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_safety_island_msgs::msg::FaultVerdict;
using autoware_safety_island_msgs::msg::IslandMode;
using autoware_system_msgs::srv::ChangeOperationMode;
using autoware_vehicle_msgs::msg::ControlModeReport;
using tier4_system_msgs::msg::CommandModeRequest;
using tier4_system_msgs::msg::CommandModeStatus;
using tier4_system_msgs::msg::CommandModeStatusItem;
using tier4_system_msgs::msg::ModeChangeAvailable;

CommandModeDeciderScript::CommandModeDeciderScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "command_mode_decider_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  pub_island_mode_ = create_publisher<IslandMode>("/si/internal/island_mode", 1);
  pub_fault_verdict_ = create_publisher<FaultVerdict>("/si/internal/fault_verdict", 1);
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);
  pub_transition_available_ =
    create_publisher<ModeChangeAvailable>("/system/command_mode/transition/available", 1);
  pub_status_ = create_publisher<CommandModeStatus>("/si/internal/command_mode_status", 1);
  sub_request_ = create_subscription<CommandModeRequest>(
    "/si/internal/command_mode", 1, std::bind(&CommandModeDeciderScript::onRequest, this, _1));
  client_operation_mode_ = create_client<ChangeOperationMode>(
    "/system/operation_mode/change_operation_mode", rclcpp::ServicesQoS());
  timer_ = create_wall_timer(
    std::chrono::milliseconds(10), std::bind(&CommandModeDeciderScript::onTick, this));

  std::printf("command_mode_decider_script: started\n");
}

void CommandModeDeciderScript::onRequest(const CommandModeRequest & msg)
{
  // A request without items changes the vehicle's control, not the mode.
  if (msg.items.begin() == msg.items.end()) {
    return;
  }
  const std::uint16_t mode = msg.items.begin()->mode;
  ++requests_;
  if (!have_decided_ || decided_ != mode) {
    std::printf(
      "command_mode_decider_script: decided %u (island mode %u, severity %u)\n",
      static_cast<unsigned>(mode), static_cast<unsigned>(island_mode_),
      static_cast<unsigned>(severity_));
  }
  decided_ = mode;
  have_decided_ = true;
}

void CommandModeDeciderScript::publishInputs(const rclcpp::Time & now)
{
  if (!island_silent_) {
    IslandMode island_mode;
    island_mode.stamp = now;
    island_mode.mode = island_mode_;
    pub_island_mode_->publish(island_mode);

    FaultVerdict verdict;
    verdict.stamp = now;
    verdict.severity = severity_;
    verdict.fault_code = fault_code_;
    pub_fault_verdict_->publish(verdict);
  }

  ControlModeReport control_mode;
  control_mode.stamp = now;
  control_mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(control_mode);

  ModeChangeAvailable transition;
  transition.stamp = now;
  transition.available = true;
  pub_transition_available_->publish(transition);

  // I3's stub: the decided mode is requested, selected and complete.
  CommandModeStatus status;
  status.stamp = now;
  for (const auto mode : kSwitcherModes) {
    const bool selected = have_decided_ && decided_ == mode;
    CommandModeStatusItem item;
    item.mode = mode;
    item.mrm = CommandModeStatusItem::NORMAL;
    item.transition = false;
    item.transition_completed = selected;
    item.request = selected;
    item.vehicle_selected = selected;
    item.network_selected = selected;
    item.command_selected = selected;
    item.command_exclusive = selected;
    item.command_enabled = selected;
    item.command_disabled = !selected;
    status.items.push_back(item);
  }
  pub_status_->publish(status);
}

bool CommandModeDeciderScript::settled(std::uint16_t mode)
{
  if (have_decided_ && decided_ == mode) {
    ++stable_ticks_;
  } else {
    stable_ticks_ = 0;
  }
  return stable_ticks_ >= kStableTicks;
}

// One row per call; true once every row has held its expected decision.
bool CommandModeDeciderScript::runRows(const Decisions & expected, Decisions & observed)
{
  const std::size_t mode = row_ / kSeverities;
  const std::size_t severity = row_ % kSeverities;
  if (!row_started_) {
    island_mode_ = static_cast<std::uint8_t>(mode);
    severity_ = static_cast<std::uint8_t>(severity);
    stable_ticks_ = 0;
    step_ticks_ = 0;
    row_started_ = true;
    return false;
  }
  if (settled(expected[mode][severity])) {
    observed[mode][severity] = decided_;
    row_started_ = false;
    ++row_;
    return row_ == kIslandModes * kSeverities;
  }
  if (step_ticks_ > kRowTicks) {
    std::printf(
      "command_mode_decider_script: row island mode %zu severity %zu expected %u, decided %u\n",
      mode, severity, static_cast<unsigned>(expected[mode][severity]),
      static_cast<unsigned>(decided_));
    fail("a row of the decision table");
  }
  return false;
}

// Rank order (design V1.0 section 10.4): within an island mode, a worse fault
// verdict never selects a higher-ranked source.
bool CommandModeDeciderScript::checkRankOrder(const Decisions & observed, const char * request)
{
  for (std::size_t mode = 0; mode < kIslandModes; ++mode) {
    for (std::size_t severity = 1; severity < kSeverities; ++severity) {
      if (rank(observed[mode][severity]) < rank(observed[mode][severity - 1])) {
        std::printf(
          "command_mode_decider_script: %s requested, island mode %zu: severity %zu decided %u "
          "above %u\n",
          request, mode, severity, static_cast<unsigned>(observed[mode][severity]),
          static_cast<unsigned>(observed[mode][severity - 1]));
        return false;
      }
    }
  }
  return true;
}

void CommandModeDeciderScript::advance(Step next)
{
  std::printf(
    "command_mode_decider_script: step %u done after %u ticks\n", static_cast<unsigned>(step_),
    static_cast<unsigned>(step_ticks_));
  step_ = next;
  step_ticks_ = 0;
  stable_ticks_ = 0;
}

void CommandModeDeciderScript::fail(const char * what)
{
  std::printf(
    "command_mode_decider_script: FAIL at step %u: %s (decided %u, %u requests)\n",
    static_cast<unsigned>(step_), what, static_cast<unsigned>(decided_),
    static_cast<unsigned>(requests_));
  finished_ = true;
}

void CommandModeDeciderScript::onTick()
{
  if (finished_) {
    return;
  }
  ++step_ticks_;
  publishInputs(this->now());

  switch (step_) {
    case Step::Startup:
      // Autoware's initial request is the stop mode, which STANDBY admits.
      if (settled(modes::stop)) {
        advance(Step::RowsStopRequested);
      } else if (step_ticks_ > kStartupTicks) {
        fail("the decider never decided the stop mode in STANDBY");
      }
      return;

    case Step::RowsStopRequested:
      if (runRows(kStopRequested, observed_stop_)) {
        if (!checkRankOrder(observed_stop_, "stop")) {
          fail("the rank order");
          return;
        }
        row_ = 0;
        island_mode_ = IslandMode::MODE_ADS_ACTIVE;
        severity_ = FaultVerdict::SEVERITY_NONE;
        advance(Step::Engage);
      }
      return;

    case Step::Engage:
      // The HPC requests the autonomous mode through the AD API.
      if (!change_sent_) {
        if (settled(modes::stop)) {
          auto request = std::make_shared<ChangeOperationMode::Request>();
          request->mode = ChangeOperationMode::Request::AUTONOMOUS;
          auto future = client_operation_mode_->async_send_request(std::move(request));
          if (future.valid()) {
            pending_change_.emplace(std::move(future));
            change_sent_ = true;
            stable_ticks_ = 0;
          }
        }
      } else if (pending_change_) {
        if (pending_change_->is_ready()) {
          ChangeOperationMode::Response response;
          if (!pending_change_->future.try_take(response).ok() || !response.status.success) {
            fail("the decider refused the autonomous mode in ADS_ACTIVE");
            return;
          }
          pending_change_.reset();
        }
      } else if (settled(modes::autonomous)) {
        advance(Step::RowsAutonomousRequested);
        return;
      }
      if (step_ticks_ > kRowTicks * 5) {
        fail("no autonomous mode after the request");
      }
      return;

    case Step::RowsAutonomousRequested:
      if (runRows(kAutonomousRequested, observed_autonomous_)) {
        if (!checkRankOrder(observed_autonomous_, "autonomous")) {
          fail("the rank order");
          return;
        }
        island_mode_ = IslandMode::MODE_ADS_ACTIVE;
        severity_ = FaultVerdict::SEVERITY_DEGRADE;
        fault_code_ = FaultEvent::CODE_NOMINAL_CONTROLLER_FAILED;
        advance(Step::NominalFailed);
      }
      return;

    case Step::NominalFailed:
      // I9's failed nominal solve, as N8 degrades on it (issue #157). The
      // verdict is to select the fallback tier (rank 3), but no fallback mode
      // is admitted until I13 exists (#10): the requested autonomous mode
      // stays, with I9's own stop command.
      if (have_decided_ && rank(decided_) == 3) {
        fail("a fallback mode was decided, and none is admitted");
        return;
      }
      if (settled(modes::autonomous)) {
        std::printf(
          "command_mode_decider_script: NOMINAL_CONTROLLER_FAILED at DEGRADE: no fallback mode "
          "admitted (#10), decided %u\n",
          static_cast<unsigned>(decided_));
        severity_ = FaultVerdict::SEVERITY_NONE;
        fault_code_ = FaultEvent::CODE_NONE;
        island_silent_ = true;
        advance(Step::Silent);
      } else if (step_ticks_ > kRowTicks) {
        fail("no decision on NOMINAL_CONTROLLER_FAILED");
      }
      return;

    case Step::Silent:
      // No island mode, no verdict: no mode is admitted, and the gate's
      // built-in stop is the one left (rank 5).
      if (settled(modes::unknown)) {
        island_silent_ = false;
        advance(Step::Resumed);
      } else if (step_ticks_ > kSilentTicks) {
        fail("a mode was still decided with the island inputs silent");
      }
      return;

    case Step::Resumed:
      // Autoware sends the new request once the unanswered one for no mode
      // times out (request_timeout, 1 s).
      if (settled(modes::autonomous)) {
        advance(Step::Done);
      } else if (step_ticks_ > kSilentTicks) {
        fail("no autonomous mode after the island inputs resumed");
      }
      return;

    case Step::Done:
      std::printf(
        "command_mode_decider_script: PASS (%zu rows twice, %u requests)\n",
        kIslandModes * kSeverities, static_cast<unsigned>(requests_));
      finished_ = true;
      return;
  }
}

}  // namespace autoware::safety_island_test_harness
