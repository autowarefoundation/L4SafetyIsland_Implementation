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

#include "autoware/safety_island_test_harness/time_quality_script.hpp"

#include <chrono>
#include <cinttypes>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_safety_island_msgs::msg::GptpSyncState;
using autoware_safety_island_msgs::msg::TimeBaseStatus;

namespace
{
constexpr std::uint32_t kTimeBaseInvalid = FaultEvent::CODE_TIME_BASE_INVALID;
// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kSilenceTimeout = 5.0;
// N12 statuses a phase may take to show its verdict: a step whose reports
// straddle the change, and the next one.
constexpr std::uint32_t kReactionCycles = 3;

// What the script plays as the gPTP stack, and the status N12 must send.
// The offset is in units of N12's bound plus a nanosecond count.
struct Phase
{
  const char * name;
  bool publishing;
  bool synchronized;
  std::int64_t bounds;
  std::int64_t extra_ns;
  bool valid;
  std::uint8_t reason;
  std::uint32_t fault_code;
};

constexpr Phase kPhases[] = {
  {"boot, no report", false, false, 0, 0, false, TimeBaseStatus::REASON_NO_REPORT, 0},
  {"lock at the bound", true, true, 1, 0, true, TimeBaseStatus::REASON_NONE, 0},
  {"offset beyond the bound", true, true, 1, 1, false, TimeBaseStatus::REASON_OFFSET_OUT_OF_BOUND,
   kTimeBaseInvalid},
  {"relock at minus the bound", true, true, -1, 0, true, TimeBaseStatus::REASON_NONE, 0},
  {"sync lost", true, false, 0, 0, false, TimeBaseStatus::REASON_NOT_SYNCHRONIZED,
   kTimeBaseInvalid},
  {"relock", true, true, 0, 0, true, TimeBaseStatus::REASON_NONE, 0},
  {"reports silent", false, false, 0, 0, false, TimeBaseStatus::REASON_NO_REPORT, kTimeBaseInvalid},
};
constexpr std::size_t kPhaseCount = sizeof(kPhases) / sizeof(kPhases[0]);
}  // namespace

TimeQualityScript::TimeQualityScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "time_quality_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  max_offset_ns_ = declare_parameter<int>("max_offset_ns");
  declare_parameter<int>("sync_timeout_ms");

  pub_sync_state_ = create_publisher<GptpSyncState>("/si/platform/gptp_sync_state", 1);
  sub_status_ = create_subscription<TimeBaseStatus>(
    "/si/internal/time_base", 1, std::bind(&TimeQualityScript::onStatus, this, _1));
  // The 802.1AS sync interval.
  timer_ =
    create_wall_timer(std::chrono::milliseconds(125), std::bind(&TimeQualityScript::onTick, this));

  last_status_ = now();
  std::printf("time_quality_script: started, bound %" PRId64 " ns\n", max_offset_ns_);
}

void TimeQualityScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  if ((now - last_status_).seconds() > kSilenceTimeout) {
    fail("no time-base status from N12");
    return;
  }
  const Phase & phase = kPhases[phase_];
  if (!phase.publishing) {
    return;
  }
  GptpSyncState state;
  state.stamp = now;
  state.synchronized = phase.synchronized;
  state.offset_ns = phase.bounds * max_offset_ns_ + phase.extra_ns;
  pub_sync_state_->publish(state);
}

void TimeQualityScript::onStatus(const TimeBaseStatus & msg)
{
  if (finished_) {
    return;
  }
  last_status_ = now();
  if (msg.valid != (msg.reason == TimeBaseStatus::REASON_NONE)) {
    fail("the reason does not agree with the verdict");
    return;
  }
  if (msg.valid && msg.fault_code != 0) {
    fail("a fault code with the time base valid");
    return;
  }
  if (!msg.valid && ever_valid_ && msg.fault_code != kTimeBaseInvalid) {
    fail("an invalid time base after a valid one is not raised as TIME_BASE_INVALID");
    return;
  }
  if (!ever_valid_ && msg.fault_code != 0) {
    fail("a fault before the time base was ever valid");
    return;
  }
  ever_valid_ = ever_valid_ || msg.valid;
  ++phase_cycles_;

  const Phase & phase = kPhases[phase_];
  if (
    msg.valid == phase.valid && msg.reason == phase.reason && msg.fault_code == phase.fault_code) {
    std::printf(
      "time_quality_script: %s: valid=%d reason=%u fault=%u after %u status(es)\n", phase.name,
      msg.valid ? 1 : 0, static_cast<unsigned>(msg.reason), static_cast<unsigned>(msg.fault_code),
      static_cast<unsigned>(phase_cycles_));
    phase_cycles_ = 0;
    if (++phase_ == kPhaseCount) {
      std::printf("time_quality_script: PASS\n");
      finished_ = true;
    }
  } else if (phase_cycles_ > kReactionCycles) {
    fail(phase.name);
  }
}

void TimeQualityScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf("time_quality_script: FAIL in phase %u: %s\n", static_cast<unsigned>(phase_), what);
  finished_ = true;
}

}  // namespace autoware::safety_island_test_harness
