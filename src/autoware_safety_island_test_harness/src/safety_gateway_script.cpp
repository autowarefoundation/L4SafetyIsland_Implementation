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

#include <autoware_adapi_v1_msgs/msg/operation_mode_state.hpp>
#include <autoware_perception_msgs/msg/predicted_objects.hpp>
#include <autoware_planning_msgs/msg/trajectory.hpp>
#include <autoware_safety_island_msgs/msg/hpc_capability.hpp>
#include <autoware_safety_island_msgs/msg/odd_status.hpp>
#include <autoware_safety_island_msgs/msg/pull_over_refuge.hpp>
#include <autoware_safety_island_msgs/msg/safety_corridor.hpp>
#include <autoware_vehicle_msgs/msg/gear_command.hpp>
#include <autoware_vehicle_msgs/msg/hazard_lights_command.hpp>
#include <autoware_vehicle_msgs/msg/turn_indicators_command.hpp>
#include <geometry_msgs/msg/accel_with_covariance_stamped.hpp>
#include <nav_msgs/msg/odometry.hpp>

#include <chrono>
#include <cstdio>
#include <functional>
#include <memory>
#include <string>
#include <thread>
#include <utility>

namespace autoware::safety_island_test_harness
{

using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_safety_island_msgs::msg::HpcHeartbeat;
using autoware_safety_island_msgs::msg::IslandSensorHealth;
using autoware_safety_island_msgs::msg::IslandState;
using autoware_safety_island_msgs::msg::TimeBaseStatus;

namespace
{
// FaultEvent.source of N1.
constexpr std::uint16_t kN1 = 1;

// Ticks of the script's 20 Hz timer. A host run measures no timing
// (docs/testing.md); the bounds only turn a missing reaction into a FAIL.
constexpr std::uint32_t kWarmupTicks = 10;
constexpr std::uint32_t kSettleTicks = 5;
constexpr std::uint32_t kPhaseTimeoutTicks = 200;

// The refuge's age limit is its max_latency in N1's contract (2 s). The
// script holds the one executor it shares with N1 for this long after
// publishing, so N1 takes the frame that much later. The margin is wide: a
// host run measures no timing.
constexpr auto kJustUnderRefugeLimit = std::chrono::milliseconds(1800);
constexpr auto kJustOverRefugeLimit = std::chrono::milliseconds(2200);

// A heartbeat cut short: the CDR header and two bytes of the stamp. Its CRC
// matches what was sent, so nano-ros passes it; it does not decode.
constexpr std::uint8_t kTruncatedHeartbeat[] = {0x00, 0x01, 0x00, 0x00, 0x01, 0x00};

enum Phase : std::size_t {
  kWarmup,
  kNoTimeBase,
  kTimeBaseValid,
  kEveryRow,
  kTruncated,
  kEgress,
  kAgeJustUnder,
  kAgeJustOver,
  kTimeBaseInvalid,
  kTimeBaseValidAgain,
  kDone,
};

constexpr const char * kPhaseNames[] = {
  "warm-up",
  "no time-base status: age checks invalid",
  "time base valid",
  "every section 8.1 row verified",
  "truncated payload",
  "egress of the section 8.2 rows",
  "refuge just under its age limit: forwarded",
  "refuge just over its age limit: E2E_VERIFY_FAIL",
  "time base invalid: TIME_BASE_INVALID, age checks invalid",
  "time base valid again",
  "done",
};

template <typename M>
class TypedRow : public GatewayRow
{
public:
  TypedRow(rclcpp::Node & node, const char * name, const std::string & from, const std::string & to)
  : name_(name)
  {
    pub_ = node.create_publisher<M>(from, 1);
    // By its bytes: the trajectory and the object list state no size bound.
    sub_ = node.create_generic_subscription(
      to.c_str(), M::TYPE_NAME, M::TYPE_HASH, rclcpp::QoS::default_profile(),
      [this](const std::uint8_t *, std::size_t) { ++verified; });
  }
  // On the heap: an unbounded type's default capacity is megabytes.
  void publish() override { pub_->publish(*std::make_unique<M>()); }
  const char * name() const override { return name_; }

private:
  const char * name_;
  typename rclcpp::Publisher<M>::SharedPtr pub_;
  rclcpp::SubscriptionHandle<rclcpp::GenericSubscription> sub_;
};

template <typename M>
std::unique_ptr<GatewayRow> row(
  rclcpp::Node & node, const char * name, const std::string & from, const std::string & to)
{
  return std::make_unique<TypedRow<M>>(node, name, from, to);
}
}  // namespace

SafetyGatewayScript::SafetyGatewayScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "safety_gateway_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  pub_heartbeat_ = create_publisher<HpcHeartbeat>("/si/in/heartbeat", 1);
  sub_verified_heartbeat_ = create_subscription<HpcHeartbeat>(
    "/si/verified/heartbeat", 1, std::bind(&SafetyGatewayScript::onVerifiedHeartbeat, this, _1));

  // Every other section 8.1 row.
  rows_.push_back(
    row<autoware_safety_island_msgs::msg::HpcCapability>(
      *this, "capability", "/si/in/capability", "/si/verified/capability"));
  rows_.push_back(
    row<autoware_safety_island_msgs::msg::OddStatus>(
      *this, "odd_status", "/si/in/odd_status", "/si/verified/odd_status"));
  rows_.push_back(
    row<nav_msgs::msg::Odometry>(
      *this, "kinematic_state", "/localization/kinematic_state", "/si/verified/kinematic_state"));
  rows_.push_back(
    row<geometry_msgs::msg::AccelWithCovarianceStamped>(
      *this, "acceleration", "/localization/acceleration", "/si/verified/acceleration"));
  rows_.push_back(
    row<autoware_vehicle_msgs::msg::GearCommand>(
      *this, "gear_cmd", "/control/command/gear_cmd", "/si/verified/gear_cmd"));
  rows_.push_back(
    row<autoware_vehicle_msgs::msg::TurnIndicatorsCommand>(
      *this, "turn_indicators_cmd", "/control/command/turn_indicators_cmd",
      "/si/verified/turn_indicators_cmd"));
  rows_.push_back(
    row<autoware_vehicle_msgs::msg::HazardLightsCommand>(
      *this, "hazard_lights_cmd", "/control/command/hazard_lights_cmd",
      "/si/verified/hazard_lights_cmd"));
  rows_.push_back(
    row<autoware_planning_msgs::msg::Trajectory>(
      *this, "trajectory", "/planning/scenario_planning/trajectory", "/si/verified/trajectory"));
  rows_.push_back(
    row<autoware_safety_island_msgs::msg::SafetyCorridor>(
      *this, "corridor", "/si/in/corridor", "/si/verified/corridor"));
  rows_.push_back(
    row<autoware_adapi_v1_msgs::msg::OperationModeState>(
      *this, "operation_mode_state", "/api/operation_mode/state",
      "/si/verified/operation_mode_state"));
  refuge_row_ = rows_.size();
  rows_.push_back(
    row<autoware_safety_island_msgs::msg::PullOverRefuge>(
      *this, "refuge", "/si/in/refuge", "/si/verified/refuge"));
  rows_.push_back(
    row<autoware_perception_msgs::msg::PredictedObjects>(
      *this, "objects", "/perception/object_recognition/objects", "/si/verified/objects"));

  pub_time_base_ = create_publisher<TimeBaseStatus>("/si/internal/time_base", 1);
  pub_island_state_ = create_publisher<IslandState>("/si/internal/island_state", 1);
  pub_sensor_health_ = create_publisher<IslandSensorHealth>("/si/internal/sensor_health", 1);
  sub_fault_ = create_subscription<FaultEvent>(
    "/si/internal/fault_event", 16, std::bind(&SafetyGatewayScript::onFault, this, _1));
  sub_out_state_ = create_subscription<IslandState>(
    "/si/out/state", 1, [this](const IslandState &) { ++out_states_; });
  sub_out_sensor_health_ = create_subscription<IslandSensorHealth>(
    "/si/out/sensor_health", 1, [this](const IslandSensorHealth &) { ++out_sensor_health_; });

  timer_ =
    create_wall_timer(std::chrono::milliseconds(50), std::bind(&SafetyGatewayScript::onTick, this));
  std::printf("safety_gateway_script: started, %zu rows\n", rows_.size() + 1);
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

void SafetyGatewayScript::publishHeartbeat()
{
  HpcHeartbeat msg;
  msg.stamp = now();
  msg.sequence = ++heartbeat_sequence_;
  msg.self_test = HpcHeartbeat::SELF_TEST_PASS;
  pub_heartbeat_->publish(msg);
}

void SafetyGatewayScript::onVerifiedHeartbeat(const HpcHeartbeat & msg)
{
  ++verified_heartbeats_;
  if (
    msg.sequence == 0 || msg.sequence > heartbeat_sequence_ ||
    msg.self_test != HpcHeartbeat::SELF_TEST_PASS) {
    ++wrong_heartbeats_;
  }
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
  if (wrong_heartbeats_ != 0) {
    fail("a verified heartbeat that is not one the script sent");
    return;
  }
  if (++phase_ticks_ > kPhaseTimeoutTicks) {
    fail("no reaction");
    return;
  }
  const std::uint32_t tick = phase_ticks_;
  switch (phase_) {
    case kWarmup:
      if (tick >= kWarmupTicks) {
        next();
      }
      break;
    case kNoTimeBase:
      // Before N12's first status every frame is rejected, with an event each.
      publishHeartbeat();
      if (verified_heartbeats_ != 0) {
        fail("a heartbeat forwarded before the time base was valid");
      } else if (e2e_faults_ >= kSettleTicks) {
        next();
      }
      break;
    case kTimeBaseValid:
      publishTimeBase(true);
      if (tick >= kSettleTicks) {
        next();
      }
      break;
    case kEveryRow: {
      publishHeartbeat();
      bool all = verified_heartbeats_ != 0;
      for (auto & r : rows_) {
        r->publish();
        all = all && r->verified != 0;
      }
      if (e2e_faults_ != 0) {
        fail("a valid frame rejected");
      } else if (all) {
        next();
      }
      break;
    }
    case kTruncated: {
      if (tick == 1) {
        verified_before_ = verified_heartbeats_;
        if (!pub_heartbeat_->publish_serialized(kTruncatedHeartbeat, sizeof(kTruncatedHeartbeat))
               .ok()) {
          fail("could not publish the truncated heartbeat");
        }
      } else if (verified_heartbeats_ != verified_before_) {
        fail("a truncated heartbeat forwarded");
      } else if (e2e_faults_ > 1) {
        fail("more than one event for one truncated frame");
      } else if (e2e_faults_ == 1 && tick >= kSettleTicks) {
        next();
      }
      break;
    }
    case kEgress: {
      IslandState state;
      state.stamp = now();
      pub_island_state_->publish(state);
      IslandSensorHealth health;
      health.stamp = now();
      pub_sensor_health_->publish(health);
      if (out_states_ != 0 && out_sensor_health_ != 0) {
        next();
      }
      break;
    }
    case kAgeJustUnder:
    case kAgeJustOver: {
      GatewayRow & refuge = *rows_[refuge_row_];
      const bool over = phase_ == kAgeJustOver;
      if (tick == 1) {
        verified_before_ = refuge.verified;
        refuge.publish();
        std::this_thread::sleep_for(over ? kJustOverRefugeLimit : kJustUnderRefugeLimit);
      } else if (!over && e2e_faults_ != 0) {
        fail("a refuge under its age limit rejected");
      } else if (!over && refuge.verified > verified_before_) {
        next();
      } else if (over && refuge.verified != verified_before_) {
        fail("a refuge over its age limit forwarded");
      } else if (over && e2e_faults_ > 1) {
        fail("more than one event for one late refuge");
      } else if (over && e2e_faults_ == 1 && tick >= kSettleTicks) {
        next();
      }
      break;
    }
    case kTimeBaseInvalid: {
      publishTimeBase(false);
      if (time_base_faults_ == 0) {
        verified_before_ = verified_heartbeats_;
        break;
      }
      // N1 relayed TIME_BASE_INVALID, so it has taken the status: from here
      // on every heartbeat is rejected.
      if (verified_heartbeats_ != verified_before_) {
        fail("a heartbeat forwarded with the time base invalid");
        break;
      }
      publishHeartbeat();
      if (e2e_faults_ >= kSettleTicks) {
        next();
      }
      break;
    }
    case kTimeBaseValidAgain: {
      publishTimeBase(true);
      if (tick <= kSettleTicks) {
        verified_before_ = verified_heartbeats_;
        e2e_faults_ = 0;
        break;
      }
      publishHeartbeat();
      if (e2e_faults_ != 0) {
        fail("a valid heartbeat rejected after the time base recovered");
      } else if (verified_heartbeats_ > verified_before_) {
        next();
      }
      break;
    }
    default:
      break;
  }
}

void SafetyGatewayScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf(
    "safety_gateway_script: FAIL in phase %s: %s (E2E_VERIFY_FAIL %u, TIME_BASE_INVALID %u, "
    "verified heartbeats %u)\n",
    kPhaseNames[phase_], what, static_cast<unsigned>(e2e_faults_),
    static_cast<unsigned>(time_base_faults_), static_cast<unsigned>(verified_heartbeats_));
  for (auto & r : rows_) {
    std::printf(
      "safety_gateway_script:   %s verified %u\n", r->name(), static_cast<unsigned>(r->verified));
  }
  finished_ = true;
}

}  // namespace autoware::safety_island_test_harness
