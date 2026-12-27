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

#include "autoware/safety_island_test_harness/sensor_health_script.hpp"

#include <chrono>
#include <cmath>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_safety_island_msgs::msg::IslandSensorHealth;
using autoware_safety_island_msgs::msg::SensorHealth;
using autoware_safety_island_msgs::msg::SensorValidity;
using sensor_msgs::msg::Image;

namespace
{
// A stamp further than this from the script's clock is not ROS time
// (a monotonic clock since boot reads years off).
constexpr double kStampSlack = 1.0;
constexpr std::uint32_t kBlackout = FaultEvent::CODE_SENSING_BLACKOUT;
constexpr std::uint16_t kSource = 17;
// PROVISIONAL (open decision 15): N17's debounce, SensorHealthConfig::WP3 in
// si_nodes::sensor_health. The blackout must not come earlier.
constexpr double kDebounce = 0.2;
// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kPhaseTimeout = 5.0;
constexpr double kSilenceTimeout = 5.0;
// How long the latch is watched with good frames again.
constexpr double kLatchWatch = 2.0;
// Messages of each kind a phase must see before it ends.
constexpr std::uint32_t kEnough = 5;

constexpr std::uint32_t kWidth = 16;
constexpr std::uint32_t kHeight = 16;

enum Phase : std::size_t { kGood, kFrozen, kGoodAgain, kPhaseCount };
const char * const kPhaseNames[] = {"good frames", "frozen frames", "good frames again"};

const SensorHealth * camera_item(const IslandSensorHealth & msg)
{
  for (const auto & item : msg.sensors) {
    if (item.sensor == SensorHealth::SENSOR_CAMERA) {
      return &item;
    }
  }
  return nullptr;
}
}  // namespace

SensorHealthScript::SensorHealthScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "sensor_health_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  pub_image_ = create_publisher<Image>("/si/sensing/camera/image", 1);
  sub_validity_ = create_subscription<SensorValidity>(
    "/si/internal/sensor_validity", 1, std::bind(&SensorHealthScript::onValidity, this, _1));
  sub_fault_ = create_subscription<FaultEvent>(
    "/si/internal/fault_event", 5, std::bind(&SensorHealthScript::onFault, this, _1));
  sub_health_ = create_subscription<IslandSensorHealth>(
    "/si/internal/sensor_health", 1, std::bind(&SensorHealthScript::onHealth, this, _1));
  // The camera's 10 Hz.
  timer_ =
    create_wall_timer(std::chrono::milliseconds(100), std::bind(&SensorHealthScript::onTick, this));

  phase_start_ = now();
  last_validity_ = now();
  std::printf("sensor_health_script: started\n");
}

void SensorHealthScript::publishFrame(std::uint32_t pattern)
{
  Image image;
  image.header.stamp = now();
  image.header.frame_id = "camera";
  image.height = kHeight;
  image.width = kWidth;
  image.encoding = "rgb8";
  image.is_bigendian = 0;
  image.step = kWidth * 3;
  for (std::uint32_t y = 0; y < kHeight; ++y) {
    for (std::uint32_t x = 0; x < kWidth; ++x) {
      // Mid grey on average, every pixel changing from one pattern to the next.
      const auto v = static_cast<std::uint8_t>((x * 7 + y * 13 + pattern * 5) % 200 + 28);
      for (int channel = 0; channel < 3; ++channel) {
        (void)image.data.push_back(v);
      }
    }
  }
  pub_image_->publish(image);
}

void SensorHealthScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  if ((now - last_validity_).seconds() > kSilenceTimeout) {
    fail("no camera validity from N17");
    return;
  }
  const double in_phase = (now - phase_start_).seconds();
  switch (phase_) {
    case kGood:
    case kGoodAgain:
      publishFrame(++frame_);
      if (phase_ == kGood) {
        last_good_frame_ = now;
        good_frame_sent_ = true;
        frozen_pattern_ = frame_;
      }
      break;
    case kFrozen:
      publishFrame(frozen_pattern_);
      break;
    default:
      return;
  }
  if (phase_ == kGoodAgain && in_phase >= kLatchWatch && latched_validity_ >= kEnough) {
    std::printf(
      "sensor_health_script: %s: still blacked out after %.1f s, %u validity message(s)\n",
      kPhaseNames[phase_], in_phase, static_cast<unsigned>(latched_validity_));
    std::printf("sensor_health_script: PASS\n");
    finished_ = true;
    return;
  }
  if (phase_ != kGoodAgain && in_phase > kPhaseTimeout) {
    fail("the phase did not complete in time");
  }
}

void SensorHealthScript::enter(std::size_t phase)
{
  std::printf(
    "sensor_health_script: %s: done after %.2f s\n", kPhaseNames[phase_],
    (now() - phase_start_).seconds());
  phase_ = phase;
  phase_start_ = now();
  latched_validity_ = 0;
}

void SensorHealthScript::onValidity(const SensorValidity & msg)
{
  if (finished_) {
    return;
  }
  last_validity_ = now();
  if (msg.sensor != SensorValidity::SENSOR_CAMERA) {
    fail("a validity for another sensor");
    return;
  }
  const bool blacked_out = msg.fault_code == kBlackout;
  if (msg.valid ? msg.fault_code != 0 : !blacked_out && msg.fault_code != 0) {
    fail("an unexpected fault code in the validity");
    return;
  }
  // The validity and the fault event leave on the same step on two topics;
  // either may arrive first.
  if (blacked_out) {
    if (phase_ == kGood) {
      fail(
        valid_seen_ == 0 ? "a blackout at boot: the first frame came after the debounce"
                         : "a blackout with good frames");
      return;
    }
    latched_ = true;
    ++latched_validity_;
  } else if (latched_) {
    fail("the camera validity is not latched invalid with SENSING_BLACKOUT");
    return;
  } else if (!msg.valid && valid_seen_ > 0) {
    fail("the camera invalid without SENSING_BLACKOUT after it was valid");
    return;
  }
  if (phase_ == kGood) {
    if (msg.valid) {
      ++valid_seen_;
    }
    if (valid_seen_ >= kEnough && health_valid_seen_) {
      enter(kFrozen);
    }
  } else if (
    phase_ == kFrozen && blackouts_ == 1 && latched_validity_ >= kEnough && health_blackout_seen_) {
    enter(kGoodAgain);
  }
}

void SensorHealthScript::onFault(const FaultEvent & msg)
{
  if (finished_) {
    return;
  }
  if (std::abs((now() - rclcpp::Time(msg.stamp)).seconds()) > kStampSlack) {
    fail("N17's FaultEvent's stamp is not ROS time");
    return;
  }
  if (msg.code != kBlackout || msg.source != kSource) {
    fail("a fault event other than SENSING_BLACKOUT from N17");
    return;
  }
  if (msg.severity != FaultEvent::SEVERITY_BLACKOUT) {
    fail("SENSING_BLACKOUT without SEVERITY_BLACKOUT");
    return;
  }
  if (phase_ == kGood) {
    fail(
      valid_seen_ == 0 ? "a blackout at boot: the first frame came after the debounce"
                       : "a blackout with good frames");
    return;
  }
  if (++blackouts_ > 1) {
    fail("a second SENSING_BLACKOUT: one per entry");
    return;
  }
  blackout_at_ = now();
  const double after = (blackout_at_ - last_good_frame_).seconds();
  if (!good_frame_sent_ || after < kDebounce) {
    fail("the blackout came before the debounce");
    return;
  }
  std::printf("sensor_health_script: SENSING_BLACKOUT %.3f s after the last good frame\n", after);
}

void SensorHealthScript::onHealth(const IslandSensorHealth & msg)
{
  if (finished_) {
    return;
  }
  const SensorHealth * camera = camera_item(msg);
  if (camera == nullptr || !camera->fitted) {
    fail("the camera is not a fitted sensor of the health report");
    return;
  }
  if (camera->available) {
    if (camera->degradation_cause != SensorHealth::CAUSE_NONE) {
      fail("a degradation cause with the camera available");
      return;
    }
    if (latched_ || blackouts_ > 0 || health_blackout_seen_) {
      fail("the health report shows the camera available after the blackout");
      return;
    }
    health_valid_seen_ = health_valid_seen_ || phase_ == kGood;
    return;
  }
  if (phase_ == kGood) {
    if (health_valid_seen_) {
      fail("the health report shows the camera unavailable with good frames");
    }
    return;
  }
  if (camera->degradation_cause != SensorHealth::CAUSE_FROZEN) {
    fail("the health report does not give the cause of the blackout as frozen");
    return;
  }
  health_blackout_seen_ = true;
}

void SensorHealthScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf(
    "sensor_health_script: FAIL in phase %s: %s\n",
    phase_ < kPhaseCount ? kPhaseNames[phase_] : "end", what);
  finished_ = true;
}

}  // namespace autoware::safety_island_test_harness
