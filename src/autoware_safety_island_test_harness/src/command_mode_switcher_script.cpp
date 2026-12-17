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

#include "autoware/safety_island_test_harness/command_mode_switcher_script.hpp"

#include <autoware_command_mode_types/modes.hpp>
#include <autoware_command_mode_types/sources.hpp>

#include <array>
#include <chrono>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

namespace
{
namespace modes = autoware::command_mode_types::modes;
namespace sources = autoware::command_mode_types::sources;

// Counted in the script's 10 ms ticks: a stall of the host stops the script
// with the switcher and adds no count. Generous: a host run measures no
// timing (docs/testing.md); the bound only turns a missing transition into a
// FAIL. A transition takes two selections and their status, a few ticks.
constexpr std::uint32_t kStartupTicks = 1000;
constexpr std::uint32_t kTransitionTicks = 50;
// How long a transition is held incomplete, or a selection unanswered.
constexpr std::uint32_t kHoldTicks = 50;
// When, within an unanswered selection, I2 decides another mode.
constexpr std::uint32_t kDecideAgainTicks = 5;

struct ModeSource
{
  std::uint16_t mode;
  std::uint16_t source;
};

// The modes of autoware_command_mode_switcher's parameter file and their
// switchers' sources.
constexpr std::array<ModeSource, 6> kModes = {{
  {modes::stop, sources::stop},
  {modes::autonomous, sources::main},
  {modes::local, sources::local},
  {modes::remote, sources::remote},
  {modes::emergency_stop, sources::emergency_stop},
  {modes::pull_over, sources::fallback},
}};
constexpr std::size_t kPairs = kModes.size() * (kModes.size() - 1);

std::uint16_t source_of(std::uint16_t mode)
{
  for (const auto & entry : kModes) {
    if (entry.mode == mode) {
      return entry.source;
    }
  }
  return sources::unknown;
}

bool same(
  const std::optional<CommandModeSwitcherScript::Selection> & a, std::uint16_t source,
  bool transition)
{
  return a && a->source == source && a->transition == transition;
}
}  // namespace

using autoware_vehicle_msgs::msg::ControlModeReport;
using autoware_vehicle_msgs::srv::ControlModeCommand;
using tier4_system_msgs::msg::CommandFilterStatus;
using tier4_system_msgs::msg::CommandModeRequest;
using tier4_system_msgs::msg::CommandModeRequestItem;
using tier4_system_msgs::msg::CommandModeStatus;
using tier4_system_msgs::msg::CommandModeStatusItem;
using tier4_system_msgs::msg::CommandSourceStatus;
using tier4_system_msgs::msg::ModeChangeAvailable;
using tier4_system_msgs::srv::SelectCommandSource;

CommandModeSwitcherScript::CommandModeSwitcherScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "command_mode_switcher_script")
{
  using std::placeholders::_1;
  using std::placeholders::_2;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  pub_request_ = create_publisher<CommandModeRequest>("/si/internal/command_mode", 1);
  // I1 publishes both as transient local, and I3 subscribes them so.
  pub_source_status_ = create_publisher<CommandSourceStatus>(
    "/si/internal/command_source/status", rclcpp::QoS(1).transient_local());
  pub_filter_status_ = create_publisher<CommandFilterStatus>(
    "/si/internal/command_filter/status", rclcpp::QoS(1).transient_local());
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);
  pub_transition_completed_ =
    create_publisher<ModeChangeAvailable>("/system/command_mode/transition/completed", 1);
  sub_status_ = create_subscription<CommandModeStatus>(
    "/si/internal/command_mode_status", 1,
    std::bind(&CommandModeSwitcherScript::onStatus, this, _1));
  srv_select_ = create_service<SelectCommandSource>("/si/internal/command_source/select");
  srv_control_mode_ = create_service<ControlModeCommand>(
    "/control/control_mode_request",
    std::bind(&CommandModeSwitcherScript::onControlModeRequest, this, _1, _2));
  timer_ = create_wall_timer(
    std::chrono::milliseconds(10), std::bind(&CommandModeSwitcherScript::onTick, this));

  std::printf("command_mode_switcher_script: started\n");
}

void CommandModeSwitcherScript::onStatus(const CommandModeStatus & msg)
{
  status_ = msg;
  ++statuses_;
}

void CommandModeSwitcherScript::onControlModeRequest(
  const ControlModeCommand::Request & request, ControlModeCommand::Response & response)
{
  ++control_mode_requests_;
  response.success = request.mode == ControlModeCommand::Request::AUTONOMOUS;
  std::printf(
    "command_mode_switcher_script: control mode request %u\n", static_cast<unsigned>(request.mode));
}

// I1's side: take every selection I3 asks for. One is answered at a time; a
// second one while the first is unanswered is counted and refused.
void CommandModeSwitcherScript::serveSelection()
{
  SelectCommandSource::Request request;
  std::int64_t seq = 0;
  while (srv_select_->take_request(request, seq).ok()) {
    const Selection selection{request.source, request.transition};
    ++log_.count;
    if (!log_.first) {
      log_.first = selection;
    }
    log_.last = selection;
    if (request.source != source_of(requested_)) {
      ++log_.foreign;
    }
    if (pending_seq_) {
      ++selections_while_pending_;
      SelectCommandSource::Response response;
      response.status.success = false;
      (void)srv_select_->send_response(seq, response);
      continue;
    }
    pending_seq_ = seq;
    pending_ = selection;
  }
  if (pending_seq_ && !hold_selection_) {
    answerSelection();
  }
}

void CommandModeSwitcherScript::answerSelection()
{
  gate_source_ = pending_->source;
  gate_filter_ = pending_->transition;
  SelectCommandSource::Response response;
  response.status.success = true;
  (void)srv_select_->send_response(*pending_seq_, response);
  pending_seq_.reset();
  pending_.reset();
}

void CommandModeSwitcherScript::publishInputs(const rclcpp::Time & now)
{
  if (requested_ != modes::unknown) {
    CommandModeRequest request;
    request.stamp = now;
    request.vehicle = vehicle_;
    CommandModeRequestItem item;
    item.mode = requested_;
    request.items.push_back(item);
    pub_request_->publish(request);
  }

  CommandSourceStatus source;
  source.stamp = now;
  source.source = gate_source_;
  pub_source_status_->publish(source);

  CommandFilterStatus filter;
  filter.stamp = now;
  filter.filter = gate_filter_;
  pub_filter_status_->publish(filter);

  ControlModeReport control_mode;
  control_mode.stamp = now;
  control_mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(control_mode);

  ModeChangeAvailable completed;
  completed.stamp = now;
  completed.available = transition_completed_;
  pub_transition_completed_->publish(completed);
}

// I2's side: decide a mode, as one item; the selections that follow belong
// to it.
void CommandModeSwitcherScript::request(std::uint16_t mode)
{
  requested_ = mode;
  log_ = SelectionLog{};
}

const CommandModeStatusItem * CommandModeSwitcherScript::item(std::uint16_t mode) const
{
  if (!status_) {
    return nullptr;
  }
  for (const auto & entry : status_->items) {
    if (entry.mode == mode) {
      return &entry;
    }
  }
  return nullptr;
}

// The mode is requested, its source is selected on the gate with the
// transition filter off, the vehicle is under autoware control and I3 reports
// the transition over.
bool CommandModeSwitcherScript::complete(std::uint16_t mode) const
{
  const auto * status = item(mode);
  return status != nullptr && status->request && status->command_selected &&
         status->vehicle_selected && !status->transition && gate_source_ == source_of(mode) &&
         !gate_filter_ && !pending_seq_;
}

// Each transition selects the target's source twice and no other: first
// with the transition filter on, then off once the mode reports its
// transition complete. The source the mode leaves is no longer requested.
bool CommandModeSwitcherScript::checkTransition(std::uint16_t from, std::uint16_t to)
{
  const auto target = source_of(to);
  const auto * left = item(from);
  if (
    log_.count == 2 && log_.foreign == 0 && same(log_.first, target, true) &&
    same(log_.last, target, false) && left != nullptr && !left->request &&
    selections_while_pending_ == 0) {
    return true;
  }
  std::printf(
    "command_mode_switcher_script: transition %u -> %u: %u selections, %u of another source, "
    "first %u/%d, last %u/%d, %u while one was unanswered\n",
    static_cast<unsigned>(from), static_cast<unsigned>(to), static_cast<unsigned>(log_.count),
    static_cast<unsigned>(log_.foreign), static_cast<unsigned>(log_.first ? log_.first->source : 0),
    log_.first && log_.first->transition ? 1 : 0,
    static_cast<unsigned>(log_.last ? log_.last->source : 0),
    log_.last && log_.last->transition ? 1 : 0, static_cast<unsigned>(selections_while_pending_));
  return false;
}

// Every ordered pair of distinct modes, one per call; true once all passed.
bool CommandModeSwitcherScript::runTransitions()
{
  const std::size_t from_index = pair_ / (kModes.size() - 1);
  std::size_t to_index = pair_ % (kModes.size() - 1);
  if (to_index >= from_index) {
    ++to_index;
  }
  const auto from = kModes[from_index].mode;
  const auto to = kModes[to_index].mode;

  if (phase_ == 0) {
    if (complete(from) && requested_ == from) {
      request(to);
      transition_ticks_ = 0;
      phase_ = 1;
    } else if (requested_ != from) {
      request(from);
      step_ticks_ = 0;
    } else if (step_ticks_ > kTransitionTicks) {
      fail("a mode before a transition was never taken");
    }
    return false;
  }

  ++transition_ticks_;
  if (complete(to)) {
    if (!checkTransition(from, to)) {
      fail("the selections of a transition");
      return false;
    }
    std::printf(
      "command_mode_switcher_script: transition %u -> %u in %u ticks\n",
      static_cast<unsigned>(from), static_cast<unsigned>(to),
      static_cast<unsigned>(transition_ticks_));
    ++transitions_;
    total_transition_ticks_ += transition_ticks_;
    if (transition_ticks_ > max_transition_ticks_) {
      max_transition_ticks_ = transition_ticks_;
    }
    phase_ = 0;
    step_ticks_ = 0;
    ++pair_;
    return pair_ == kPairs;
  }
  if (transition_ticks_ > kTransitionTicks) {
    std::printf(
      "command_mode_switcher_script: transition %u -> %u not over after %u ticks\n",
      static_cast<unsigned>(from), static_cast<unsigned>(to),
      static_cast<unsigned>(transition_ticks_));
    fail("the transition time");
  }
  return false;
}

// The autonomous mode under autoware control waits for the HPC's
// transition-completed flag with the transition filter on: while it is held
// false, I3 asks the gate for nothing.
bool CommandModeSwitcherScript::runHoldIncomplete()
{
  const auto * autonomous = item(modes::autonomous);
  switch (phase_) {
    case 0:
      if (requested_ != modes::stop) {
        request(modes::stop);
      } else if (complete(modes::stop)) {
        transition_completed_ = false;
        request(modes::autonomous);
        step_ticks_ = 0;
        phase_ = 1;
      }
      break;
    case 1:
      if (
        gate_source_ == sources::main && gate_filter_ && autonomous != nullptr &&
        autonomous->command_selected && autonomous->transition) {
        mark_ticks_ = step_ticks_;
        mark_count_ = log_.count;
        phase_ = 2;
      }
      break;
    case 2:
      if (
        log_.count != mark_count_ || gate_source_ != sources::main || !gate_filter_ ||
        autonomous == nullptr || !autonomous->transition) {
        fail("a selection or the end of the transition while it was incomplete");
        return false;
      }
      if (step_ticks_ - mark_ticks_ >= kHoldTicks) {
        transition_completed_ = true;
        step_ticks_ = 0;
        phase_ = 3;
      }
      break;
    default:
      if (complete(modes::autonomous)) {
        if (log_.count != mark_count_ + 1 || !same(log_.last, sources::main, false)) {
          fail("the selection that ends the transition");
          return false;
        }
        std::printf(
          "command_mode_switcher_script: autonomous held incomplete %u ticks with no selection, "
          "then over in %u ticks\n",
          static_cast<unsigned>(kHoldTicks), static_cast<unsigned>(step_ticks_));
        return true;
      }
      break;
  }
  if (phase_ != 2 && step_ticks_ > kTransitionTicks) {
    fail("the incomplete transition");
  }
  return false;
}

// The gate leaves a selection unanswered; meanwhile I2 decides another mode.
// I3 asks for no second selection until the first is answered, and the
// gate's source stays where it was; then I3 goes on to the newer mode.
bool CommandModeSwitcherScript::runHoldSelection()
{
  switch (phase_) {
    case 0:
      hold_selection_ = true;
      request(modes::emergency_stop);
      step_ticks_ = 0;
      phase_ = 1;
      break;
    case 1:
      if (pending_) {
        mark_ticks_ = step_ticks_;
        phase_ = 2;
      }
      break;
    case 2:
      if (step_ticks_ - mark_ticks_ == kDecideAgainTicks) {
        requested_ = modes::stop;
      }
      if (selections_while_pending_ != 0 || gate_source_ != sources::main) {
        fail("a selection or a source change while a selection was unanswered");
        return false;
      }
      if (step_ticks_ - mark_ticks_ >= kHoldTicks) {
        hold_selection_ = false;
        step_ticks_ = 0;
        phase_ = 3;
      }
      break;
    default:
      if (complete(modes::stop)) {
        if (
          log_.count != 3 || !same(log_.first, sources::emergency_stop, true) ||
          !same(log_.last, sources::stop, false) || selections_while_pending_ != 0) {
          fail("the selections after the unanswered one");
          return false;
        }
        std::printf(
          "command_mode_switcher_script: selection held %u ticks with no other selection, "
          "then sources %u -> %u -> %u\n",
          static_cast<unsigned>(kHoldTicks), static_cast<unsigned>(sources::main),
          static_cast<unsigned>(sources::emergency_stop), static_cast<unsigned>(sources::stop));
        return true;
      }
      break;
  }
  if (phase_ != 2 && step_ticks_ > kTransitionTicks) {
    fail("the unanswered selection");
  }
  return false;
}

void CommandModeSwitcherScript::advance(Step next)
{
  std::printf(
    "command_mode_switcher_script: step %u done after %u ticks\n", static_cast<unsigned>(step_),
    static_cast<unsigned>(step_ticks_));
  step_ = next;
  step_ticks_ = 0;
  phase_ = 0;
}

void CommandModeSwitcherScript::fail(const char * what)
{
  std::printf(
    "command_mode_switcher_script: FAIL at step %u phase %u: %s (requested %u, gate source %u, "
    "filter %d, %u statuses)\n",
    static_cast<unsigned>(step_), static_cast<unsigned>(phase_), what,
    static_cast<unsigned>(requested_), static_cast<unsigned>(gate_source_), gate_filter_ ? 1 : 0,
    static_cast<unsigned>(statuses_));
  finished_ = true;
}

void CommandModeSwitcherScript::onTick()
{
  if (finished_) {
    return;
  }
  ++step_ticks_;
  serveSelection();
  publishInputs(this->now());

  switch (step_) {
    case Step::Startup:
      // I2's first decision comes with autoware control; I3 selects the stop
      // source and asks the vehicle for autoware control.
      if (phase_ == 0) {
        bool all = true;
        for (const auto & entry : kModes) {
          all = all && item(entry.mode) != nullptr;
        }
        if (all) {
          vehicle_ = CommandModeRequest::AUTOWARE;
          request(modes::stop);
          phase_ = 1;
        }
      } else {
        // I2 sends the autoware control once; I3 has taken it when it
        // reports the stop mode requested.
        const auto * stop = item(modes::stop);
        if (stop != nullptr && stop->request) {
          vehicle_ = CommandModeRequest::NONE;
        }
        if (control_mode_requests_ > 0 && complete(modes::stop)) {
          advance(Step::Transitions);
          return;
        }
      }
      if (step_ticks_ > kStartupTicks) {
        fail("the switcher never took the stop mode");
      }
      return;

    case Step::Transitions:
      if (runTransitions()) {
        advance(Step::HoldIncomplete);
      }
      return;

    case Step::HoldIncomplete:
      if (runHoldIncomplete()) {
        advance(Step::HoldSelection);
      }
      return;

    case Step::HoldSelection:
      if (runHoldSelection()) {
        advance(Step::Done);
      }
      return;

    case Step::Done:
      std::printf(
        "command_mode_switcher_script: PASS (%u transitions, at most %u ticks, %u on average)\n",
        static_cast<unsigned>(transitions_), static_cast<unsigned>(max_transition_ticks_),
        static_cast<unsigned>(transitions_ ? total_transition_ticks_ / transitions_ : 0));
      finished_ = true;
      return;
  }
}

}  // namespace autoware::safety_island_test_harness
