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

#include "autoware/safety_island_test_harness/route_state_script.hpp"

#include <cmath>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

namespace
{
// A stamp further than this from the script's clock is not ROS time
// (a monotonic clock since boot reads years off).
constexpr double kStampSlack = 1.0;
// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kStartupTimeout = 10.0;
constexpr double kReactionTimeout = 3.0;
// Script ticks (10 ms) a step without gear P lasts: longer than I5's
// standstill hold, so a P that must not come would have come.
constexpr std::uint32_t kNoParkTicks = 200;
// Script ticks the vehicle moves before the blackout verdict, so that N3 has
// the speed when the verdict steps it.
constexpr std::uint32_t kVerdictDelayTicks = 20;
// Script ticks the expected gear must then hold.
constexpr std::uint32_t kHoldTicks = 30;
// Route states and gear commands a step without gear P must see at the least.
constexpr std::uint32_t kMinMessages = 100;
// Autoware's vehicle_stop_duration_ (stop_mode_operator.hpp), not a parameter.
constexpr double kStopDuration = 1.0;
// FaultCode (si_core::fault_code).
constexpr std::uint32_t kActuatorNotTracking = 5;
constexpr std::uint32_t kSensingBlackout = 6;
}  // namespace

using autoware_planning_msgs::msg::RouteState;
using autoware_safety_island_msgs::msg::FaultVerdict;
using autoware_safety_island_msgs::msg::IslandMode;
using autoware_vehicle_msgs::msg::GearCommand;
using autoware_vehicle_msgs::msg::SteeringReport;
using autoware_vehicle_msgs::msg::VelocityReport;

namespace
{
const char * name(const std::uint8_t step)
{
  switch (step) {
    case 1:
      return "STANDBY at standstill";
    case 2:
      return "BLACKOUT, braking";
    case 3:
      return "SAFE_STOP at standstill";
    case 4:
      return "new BLACKOUT, moving";
    default:
      return "startup";
  }
}

std::int64_t nanos(const builtin_interfaces::msg::Time & stamp)
{
  return static_cast<std::int64_t>(stamp.sec) * 1000000000 + stamp.nanosec;
}
}  // namespace

RouteStateScript::RouteStateScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "route_state_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  // I5's own values, from its parameter file (the test launch file passes it).
  declare_parameter<double>("rate");
  declare_parameter<double>("stop_hold_acceleration");
  enable_auto_parking_ = declare_parameter<bool>("enable_auto_parking");

  pub_verdict_ = create_publisher<FaultVerdict>("/si/internal/fault_verdict", 1);
  pub_velocity_ = create_publisher<VelocityReport>("/vehicle/status/velocity_status", 1);
  pub_steering_ = create_publisher<SteeringReport>("/vehicle/status/steering_status", 1);
  sub_island_mode_ = create_subscription<IslandMode>(
    "/si/internal/island_mode", 10, std::bind(&RouteStateScript::onIslandMode, this, _1));
  sub_route_state_ = create_subscription<RouteState>(
    "/planning/route_state", 10, std::bind(&RouteStateScript::onRouteState, this, _1));
  sub_gear_ = create_subscription<GearCommand>(
    "/system/stop_mode/gear_cmd", 10, std::bind(&RouteStateScript::onGear, this, _1));
  timer_ =
    create_wall_timer(std::chrono::milliseconds(10), std::bind(&RouteStateScript::onTick, this));

  step_start_ = now();
  std::printf("route_state_script: started\n");
}

void RouteStateScript::onIslandMode(const IslandMode & msg)
{
  if (finished_) {
    return;
  }
  if (std::abs((now() - rclcpp::Time(msg.stamp)).seconds()) > kStampSlack) {
    fail("N3's IslandMode's stamp is not ROS time");
    return;
  }
  mode_ = msg.mode;
  switch (step_) {
    case Step::Standby:
      if (msg.mode != IslandMode::MODE_STANDBY) {
        fail("N3 left STANDBY");
      }
      break;
    case Step::Braking:
      if (msg.mode == IslandMode::MODE_EMERGENCY_STOP) {
        mode_reached_ = true;
      } else if (mode_reached_ || msg.mode != IslandMode::MODE_STANDBY) {
        fail("N3 left EMERGENCY_STOP while the vehicle moves");
      }
      break;
    case Step::Stopped:
      if (msg.mode == IslandMode::MODE_SAFE_STOP) {
        mode_reached_ = true;
      } else if (mode_reached_ || msg.mode != IslandMode::MODE_EMERGENCY_STOP) {
        fail("N3 left SAFE_STOP");
      }
      break;
    case Step::NewBlackout:
      if (msg.mode == IslandMode::MODE_EMERGENCY_STOP) {
        if (!mode_reached_) {
          transition_stamp_ = nanos(msg.stamp);
        }
        mode_reached_ = true;
      } else if (mode_reached_ || msg.mode != IslandMode::MODE_SAFE_STOP) {
        fail("N3 left EMERGENCY_STOP while the vehicle moves");
      }
      break;
    default:
      break;
  }
}

void RouteStateScript::onRouteState(const RouteState & msg)
{
  if (finished_) {
    return;
  }
  if (std::abs((now() - rclcpp::Time(msg.stamp)).seconds()) > kStampSlack) {
    fail("N3's RouteState's stamp is not ROS time");
    return;
  }
  ++route_states_;
  switch (step_) {
    case Step::Standby:
    case Step::Braking:
      if (msg.state != RouteState::UNKNOWN) {
        fail("a route state other than UNKNOWN outside SAFE_STOP");
      }
      break;
    case Step::Stopped:
      if (msg.state == RouteState::UNSET) {
        route_state_reached_ = true;
      } else if (route_state_reached_ || msg.state != RouteState::UNKNOWN) {
        fail("a route state other than UNSET in SAFE_STOP");
      }
      break;
    case Step::NewBlackout:
      if (msg.state == RouteState::UNKNOWN) {
        if (!route_state_reached_) {
          unknown_stamp_ = nanos(msg.stamp);
        }
        route_state_reached_ = true;
      } else if (route_state_reached_ || msg.state != RouteState::UNSET) {
        fail("a route state other than UNKNOWN after SAFE_STOP");
      }
      break;
    default:
      break;
  }
}

void RouteStateScript::onGear(const GearCommand & msg)
{
  if (finished_) {
    return;
  }
  ++gears_;
  const bool park = msg.command == GearCommand::PARK;
  switch (step_) {
    case Step::Standby:
      if (park) {
        fail("gear P in STANDBY");
      }
      break;
    case Step::Braking:
      if (park) {
        fail("gear P while the vehicle moves");
      }
      break;
    case Step::Stopped:
      if (park && !expected_gear_seen_) {
        expected_gear_seen_ = true;
        expected_gear_delay_ = (rclcpp::Time(msg.stamp) - step_start_).seconds();
        if (expected_gear_delay_ < kStopDuration - 1e-3) {
          fail("gear P before the standstill was held");
        } else if (!route_state_reached_) {
          fail("gear P before N3's route state UNSET");
        }
      } else if (!park && expected_gear_seen_) {
        fail("gear P dropped in SAFE_STOP");
      }
      break;
    case Step::NewBlackout:
      if (!park && !expected_gear_seen_) {
        expected_gear_seen_ = true;
        expected_gear_delay_ = (rclcpp::Time(msg.stamp) - step_start_).seconds();
      } else if (park && expected_gear_seen_) {
        fail("gear P again while the vehicle moves");
      }
      break;
    default:
      break;
  }
}

void RouteStateScript::publishInputs(const rclcpp::Time & now)
{
  // N8 repeats its latched verdict every cycle.
  FaultVerdict verdict;
  verdict.stamp = now;
  verdict.severity = severity_;
  verdict.fault_code = fault_code_;
  pub_verdict_->publish(verdict);

  VelocityReport velocity;
  velocity.header.stamp = now;
  velocity.longitudinal_velocity = static_cast<float>(velocity_);
  pub_velocity_->publish(velocity);

  SteeringReport steering;
  steering.stamp = now;
  pub_steering_->publish(steering);
}

void RouteStateScript::enter(const Step step, const rclcpp::Time & now)
{
  step_ = step;
  step_start_ = now;
  step_ticks_ = 0;
  route_states_ = 0;
  gears_ = 0;
  mode_reached_ = false;
  route_state_reached_ = false;
  expected_gear_seen_ = false;
  expected_gear_delay_ = 0.0;
  switch (step) {
    case Step::Braking:
      velocity_ = 3.0;
      break;
    case Step::Stopped:
      velocity_ = 0.0;
      break;
    case Step::NewBlackout:
      velocity_ = 1.0;
      break;
    default:
      break;
  }
}

void RouteStateScript::fail(const char * what)
{
  std::printf(
    "route_state_script: FAIL at step %s: %s (%u route states, %u gears this step)\n",
    name(static_cast<std::uint8_t>(step_)), what, route_states_, gears_);
  finished_ = true;
}

void RouteStateScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  const double elapsed = (now - step_start_).seconds();
  ++step_ticks_;
  const char * step_name = name(static_cast<std::uint8_t>(step_));

  switch (step_) {
    case Step::Startup:
      if (!enable_auto_parking_) {
        fail("enable_auto_parking is off in I5's parameter file");
        return;
      }
      if (mode_ == IslandMode::MODE_STANDBY && route_states_ > 0 && gears_ > 0) {
        std::printf("route_state_script: N3 in STANDBY, I5 commanding\n");
        enter(Step::Standby, now);
      } else if (elapsed > kStartupTimeout) {
        fail("N3 never reached STANDBY with I5 commanding");
        return;
      }
      break;
    case Step::Standby:
      if (step_ticks_ >= kNoParkTicks) {
        if (route_states_ < kMinMessages || gears_ < kMinMessages) {
          fail("N3 or I5 stopped publishing");
          return;
        }
        std::printf(
          "route_state_script: %s: route state UNKNOWN and gear NONE throughout, %u route "
          "states, %u gears\n",
          step_name, route_states_, gears_);
        enter(Step::Braking, now);
      }
      break;
    case Step::Braking:
      if (step_ticks_ == kVerdictDelayTicks) {
        severity_ = FaultVerdict::SEVERITY_BLACKOUT;
        fault_code_ = kSensingBlackout;
      }
      if (step_ticks_ >= kVerdictDelayTicks + kNoParkTicks) {
        if (!mode_reached_ || route_states_ < kMinMessages || gears_ < kMinMessages) {
          fail("no EMERGENCY_STOP, or N3 or I5 stopped publishing");
          return;
        }
        std::printf(
          "route_state_script: %s: EMERGENCY_STOP, route state UNKNOWN and gear NONE "
          "throughout, %u route states, %u gears\n",
          step_name, route_states_, gears_);
        enter(Step::Stopped, now);
      }
      break;
    case Step::Stopped:
      if (expected_gear_seen_ && elapsed >= expected_gear_delay_ + kHoldTicks * 0.01) {
        std::printf(
          "route_state_script: %s: route state UNSET, gear P after %.0f ms, %u route states, "
          "%u gears\n",
          step_name, expected_gear_delay_ * 1000.0, route_states_, gears_);
        enter(Step::NewBlackout, now);
      } else if (elapsed > kReactionTimeout) {
        fail(mode_reached_ ? "no gear P in SAFE_STOP at standstill" : "N3 never reached SAFE_STOP");
        return;
      }
      break;
    case Step::NewBlackout:
      if (step_ticks_ == kVerdictDelayTicks) {
        fault_code_ = kActuatorNotTracking;
      }
      if (
        mode_reached_ && route_state_reached_ && expected_gear_seen_ &&
        step_ticks_ >= kVerdictDelayTicks + kHoldTicks) {
        if (transition_stamp_ != unknown_stamp_) {
          fail("the route state UNKNOWN came in another cycle than EMERGENCY_STOP");
          return;
        }
        std::printf(
          "route_state_script: %s: gear NONE after %.0f ms, EMERGENCY_STOP and route state "
          "UNKNOWN in one cycle, %u route states, %u gears\n",
          step_name, expected_gear_delay_ * 1000.0, route_states_, gears_);
        step_ = Step::Done;
        std::printf("route_state_script: PASS\n");
        finished_ = true;
        return;
      }
      if (elapsed > kReactionTimeout) {
        fail(
          mode_reached_ ? "gear P never dropped or no route state UNKNOWN"
                        : "N3 never left SAFE_STOP");
        return;
      }
      break;
    default:
      break;
  }
  publishInputs(now);
}

}  // namespace autoware::safety_island_test_harness
