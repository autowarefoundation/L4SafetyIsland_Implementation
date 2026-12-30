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

#include "autoware/safety_island_test_harness/safety_gateway_script.hpp"

#include <array>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <functional>
#include <vector>

namespace autoware::safety_island_test_harness
{

using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_safety_island_msgs::msg::HpcCapability;
using autoware_safety_island_msgs::msg::TimeBaseStatus;

namespace
{
// FaultEvent.source of N1.
constexpr std::uint16_t kN1 = 1;

// The capability vector's and the heartbeat's Data IDs
// (bringup launch/interfaces.contract.yaml).
constexpr std::uint16_t kCapabilityDataId = 0x01;
constexpr std::uint16_t kHeartbeatDataId = 0x03;

// The capability vector's age limit: the max_latency of every subscriber of
// it, this script's included (test/safety_gateway.contract.yaml).
constexpr std::int64_t kAgeLimitMs = 300;
constexpr std::int64_t kJustUnderMs = kAgeLimitMs - 10;
constexpr std::int64_t kJustOverMs = kAgeLimitMs + 10;

// Ticks of the script's 20 Hz timer. N1 drains its verdicts every 10 ms; a
// host run measures no timing (docs/testing.md), the bounds only turn a
// missing or extra event into a FAIL.
constexpr std::uint32_t kWarmupTicks = 10;
constexpr std::uint32_t kGoodTicks = 10;
constexpr std::uint32_t kSettleTicks = 6;

// A companion frame (nano-ros nros_rmw::companion): data_id u16, counter u8,
// length u32, timestamp u64 ns, CRC-32 u32, all big-endian, then the payload.
constexpr std::size_t kHeaderBytes = 19;
constexpr std::size_t kCrcCoveredBytes = 15;

enum Phase : std::size_t {
  kWarmup,
  kGood,
  kCorrupted,
  kWrongDataId,
  kRepeated,
  kAgeJustUnder,
  kAgeJustOver,
  kTimeBaseInvalid,
  kTimeBaseValid,
  kDone,
};

constexpr const char * kPhaseNames[] = {
  "warm-up",
  "good frames: no event",
  "CRC mismatch: one E2E_VERIFY_FAIL",
  "another interface's Data ID: one E2E_VERIFY_FAIL",
  "repeated frame: one E2E_VERIFY_FAIL",
  "just under the age limit: delivered, no event",
  "just over the age limit: one E2E_VERIFY_FAIL",
  "time base invalid: one TIME_BASE_INVALID",
  "time base valid: no event",
  "done",
};

// CRC-32/ISO-HDLC, the companion frame's.
std::uint32_t crc32(std::uint32_t crc, const std::uint8_t * data, std::size_t len)
{
  for (std::size_t i = 0; i < len; ++i) {
    crc ^= data[i];
    for (int bit = 0; bit < 8; ++bit) {
      crc = (crc >> 1) ^ (0xEDB88320U & (0U - (crc & 1U)));
    }
  }
  return crc;
}

void put_be(std::vector<std::uint8_t> & out, std::uint64_t value, int bytes)
{
  for (int i = bytes - 1; i >= 0; --i) {
    out.push_back(static_cast<std::uint8_t>(value >> (8 * i)));
  }
}

void put_le32(std::vector<std::uint8_t> & out, std::uint32_t value)
{
  for (int i = 0; i < 4; ++i) {
    out.push_back(static_cast<std::uint8_t>(value >> (8 * i)));
  }
}

// HpcCapability as rmw_serialize emits it: CDR little-endian, encapsulation
// first, every field at its natural alignment.
std::vector<std::uint8_t> capability_cdr(const rclcpp::Time & stamp)
{
  std::vector<std::uint8_t> out{0x00, 0x01, 0x00, 0x00};
  const std::int64_t ns = stamp.nanoseconds();
  put_le32(out, static_cast<std::uint32_t>(ns / 1000000000));
  put_le32(out, static_cast<std::uint32_t>(ns % 1000000000));
  out.push_back(1);  // perception_ok
  out.push_back(1);  // localization_ok
  out.push_back(1);  // planning_ok
  out.push_back(0);  // padding to the float32
  const float margin = 0.5F;
  const float confidence = 0.9F;
  std::uint32_t bits = 0;
  std::memcpy(&bits, &margin, sizeof(bits));
  put_le32(out, bits);
  std::memcpy(&bits, &confidence, sizeof(bits));
  put_le32(out, bits);
  out.push_back(HpcCapability::SELF_TEST_PASS);
  out.push_back(0);  // remote_takeover_requested
  out.push_back(HpcCapability::TAKEOVER_REASON_NONE);
  return out;
}
}  // namespace

SafetyGatewayScript::SafetyGatewayScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "safety_gateway_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  // The companion topic of the capability vector: frames written here reach
  // the transport's check exactly as the HPC's preloaded library sends them.
  pub_companion_ = create_publisher<std_msgs::msg::UInt8MultiArray>("/si/e2e/si/in/capability", 1);
  // A plain subscription on a topic it requires: it stands only because N1
  // installed the image's fault sink before it was created.
  sub_capability_ = create_subscription<HpcCapability>(
    "/si/in/capability", 1, [this](const HpcCapability &) { ++received_; });
  pub_time_base_ = create_publisher<TimeBaseStatus>("/si/internal/time_base", 1);
  sub_fault_ = create_subscription<FaultEvent>(
    "/si/internal/fault_event", 16, std::bind(&SafetyGatewayScript::onFault, this, _1));

  timer_ =
    create_wall_timer(std::chrono::milliseconds(50), std::bind(&SafetyGatewayScript::onTick, this));
  std::printf("safety_gateway_script: started\n");
}

std::vector<std::uint8_t> SafetyGatewayScript::frame(std::uint16_t data_id, std::int64_t age_ms)
{
  const std::vector<std::uint8_t> payload = capability_cdr(now());
  const auto wall = std::chrono::system_clock::now() - std::chrono::milliseconds(age_ms);
  const auto stamp_ns = static_cast<std::uint64_t>(
    std::chrono::duration_cast<std::chrono::nanoseconds>(wall.time_since_epoch()).count());

  std::vector<std::uint8_t> head;
  put_be(head, data_id, 2);
  head.push_back(counter_);
  put_be(head, payload.size(), 4);
  put_be(head, stamp_ns, 8);
  std::uint32_t crc = crc32(0xFFFFFFFFU, head.data(), kCrcCoveredBytes);
  crc = crc32(crc, payload.data(), payload.size()) ^ 0xFFFFFFFFU;
  put_be(head, crc, 4);

  // std_msgs/msg/UInt8MultiArray: encapsulation, an empty layout, then data.
  std::vector<std::uint8_t> message{0x00, 0x01, 0x00, 0x00};
  put_le32(message, 0);
  put_le32(message, 0);
  put_le32(message, static_cast<std::uint32_t>(kHeaderBytes + payload.size()));
  message.insert(message.end(), head.begin(), head.end());
  message.insert(message.end(), payload.begin(), payload.end());
  return message;
}

void SafetyGatewayScript::send(const std::vector<std::uint8_t> & message)
{
  if (!pub_companion_->publish_serialized(message.data(), message.size()).ok()) {
    fail("could not publish a companion frame");
  }
}

void SafetyGatewayScript::sendGood()
{
  last_good_ = frame(kCapabilityDataId, 0);
  ++counter_;
  send(last_good_);
}

void SafetyGatewayScript::publishTimeBase(bool valid)
{
  TimeBaseStatus msg;
  msg.stamp = now();
  msg.valid = valid;
  msg.reason = valid ? TimeBaseStatus::REASON_NONE : TimeBaseStatus::REASON_OFFSET_OUT_OF_BOUND;
  msg.fault_code = valid ? 0 : FaultEvent::CODE_TIME_BASE_INVALID;
  pub_time_base_->publish(msg);
}

void SafetyGatewayScript::onFault(const FaultEvent & msg)
{
  if (msg.source != kN1) {
    ++other_faults_;
  } else if (msg.code == FaultEvent::CODE_E2E_VERIFY_FAIL) {
    ++e2e_faults_;
  } else if (msg.code == FaultEvent::CODE_TIME_BASE_INVALID) {
    ++time_base_faults_;
  } else {
    ++other_faults_;
  }
}

void SafetyGatewayScript::next()
{
  std::printf(
    "safety_gateway_script: %s: ok after %u tick(s)\n", kPhaseNames[phase_],
    static_cast<unsigned>(phase_ticks_));
  ++phase_;
  phase_ticks_ = 0;
  e2e_faults_ = 0;
  time_base_faults_ = 0;
  received_before_ = received_;
  if (phase_ == kDone) {
    std::printf("safety_gateway_script: PASS\n");
    finished_ = true;
  }
}

void SafetyGatewayScript::onTick()
{
  if (finished_) {
    return;
  }
  if (other_faults_ != 0) {
    fail("a fault event that is not N1's E2E_VERIFY_FAIL or TIME_BASE_INVALID");
    return;
  }
  const std::uint32_t tick = ++phase_ticks_;
  // The events a phase expects once it settled: none for good frames, one
  // for the one bad frame it sends on its first tick.
  std::uint32_t expected_e2e = 0;
  std::uint32_t expected_time_base = 0;
  switch (phase_) {
    case kWarmup:
      if (tick >= kWarmupTicks) {
        next();
      }
      return;
    case kGood:
      sendGood();
      if (tick < kGoodTicks + kSettleTicks) {
        break;
      }
      if (received_ == received_before_) {
        fail("no good frame delivered");
        return;
      }
      break;
    case kCorrupted:
      if (tick == 1) {
        std::vector<std::uint8_t> bad = frame(kCapabilityDataId, 0);
        bad.back() ^= 0x01U;
        send(bad);
      } else {
        sendGood();
      }
      expected_e2e = 1;
      break;
    case kWrongDataId:
      if (tick == 1) {
        send(frame(kHeartbeatDataId, 0));
      } else {
        sendGood();
      }
      expected_e2e = 1;
      break;
    case kRepeated:
      if (tick == 1) {
        send(last_good_);
      } else {
        sendGood();
      }
      expected_e2e = 1;
      break;
    case kAgeJustUnder:
    case kAgeJustOver:
      if (tick == 1) {
        received_before_ = received_;
        send(frame(kCapabilityDataId, phase_ == kAgeJustOver ? kJustOverMs : kJustUnderMs));
        ++counter_;
        return;
      }
      if (tick == kSettleTicks / 2) {
        // Nothing else sent yet: only the aged frame can have been delivered.
        const bool delivered = received_ != received_before_;
        if (phase_ == kAgeJustUnder && !delivered) {
          fail("a frame just under the age limit not delivered");
          return;
        }
        if (phase_ == kAgeJustOver && delivered) {
          fail("a frame just over the age limit delivered");
          return;
        }
      }
      if (tick > kSettleTicks / 2) {
        sendGood();
      }
      expected_e2e = phase_ == kAgeJustOver ? 1 : 0;
      break;
    case kTimeBaseInvalid:
    case kTimeBaseValid:
      if (tick == 1) {
        publishTimeBase(phase_ == kTimeBaseValid);
      }
      sendGood();
      expected_time_base = phase_ == kTimeBaseInvalid ? 1 : 0;
      break;
    default:
      return;
  }
  if (e2e_faults_ > expected_e2e) {
    fail("more E2E_VERIFY_FAIL events than bad frames");
  } else if (time_base_faults_ > expected_time_base) {
    fail("more TIME_BASE_INVALID events than invalid statuses");
  } else if (tick >= kSettleTicks && phase_ != kGood) {
    if (e2e_faults_ != expected_e2e || time_base_faults_ != expected_time_base) {
      fail("an event missing");
    } else {
      next();
    }
  } else if (phase_ == kGood && tick >= kGoodTicks + kSettleTicks) {
    next();
  }
}

void SafetyGatewayScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf(
    "safety_gateway_script: FAIL in phase %s: %s (E2E_VERIFY_FAIL %u, TIME_BASE_INVALID %u, "
    "other %u, delivered %u)\n",
    kPhaseNames[phase_], what, static_cast<unsigned>(e2e_faults_),
    static_cast<unsigned>(time_base_faults_), static_cast<unsigned>(other_faults_),
    static_cast<unsigned>(received_));
  finished_ = true;
}

}  // namespace autoware::safety_island_test_harness
