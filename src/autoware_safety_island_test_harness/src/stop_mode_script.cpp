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

#include "autoware/safety_island_test_harness/stop_mode_script.hpp"

#include <cmath>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

namespace
{
// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kStartupTimeout = 10.0;
constexpr double kReactionTimeout = 3.0;
// Script ticks (10 ms) a moving step lasts: longer than I5's standstill hold,
// so a P that a moving vehicle must not get would have come.
constexpr std::uint32_t kMovingTicks = 150;
// Script ticks the expected gear must then hold.
constexpr std::uint32_t kHoldTicks = 30;
// Control commands a moving step must see at the least.
constexpr std::uint32_t kMinControls = 50;
// Autoware's vehicle_stop_duration_ and vehicle_stop_timeout_
// (stop_mode_operator.hpp), not parameters.
constexpr double kStopDuration = 1.0;
constexpr double kStopTimeout = 1.0;
// I16's steering angle, held by the stop command.
constexpr double kSteering = 0.1;
// Float32 on the wire.
constexpr double kEps = 1e-4;
}  // namespace

using autoware_control_msgs::msg::Control;
using autoware_planning_msgs::msg::RouteState;
using autoware_vehicle_msgs::msg::GearCommand;
using autoware_vehicle_msgs::msg::SteeringReport;
using autoware_vehicle_msgs::msg::VelocityReport;

namespace
{
struct StepSpec
{
  const char * name;
  std::uint8_t gear;  // the gear the step expects
  bool strict;        // the other gear fails from the step's start, not after the first expected
  double min_delay;   // the expected gear may not come earlier [s]
};

StepSpec spec(const std::uint8_t step)
{
  switch (step) {
    case 1:
      return {"moving", GearCommand::NONE, true, 0.0};
    case 2:
      return {"creeping", GearCommand::NONE, true, 0.0};
    case 3:
      return {"standstill", GearCommand::PARK, false, kStopDuration};
    case 4:
      return {"standstill, route set", GearCommand::NONE, false, 0.0};
    case 5:
      return {"standstill, route arrived", GearCommand::PARK, false, 0.0};
    case 6:
      return {"moving again", GearCommand::NONE, false, 0.0};
    case 7:
      return {"standstill again", GearCommand::PARK, false, kStopDuration};
    case 8:
      // The last report was sent one script tick before the step.
      return {"vehicle status lost", GearCommand::NONE, false, kStopTimeout - 0.02};
    default:
      return {"startup", GearCommand::NONE, false, 0.0};
  }
}
}  // namespace

StopModeScript::StopModeScript(rclcpp::NodeHandle handle) : rclcpp::Node(handle, "stop_mode_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  // I5's own values, from its parameter file (the test launch file passes it).
  declare_parameter<double>("rate");
  stop_hold_acceleration_ = declare_parameter<double>("stop_hold_acceleration");
  enable_auto_parking_ = declare_parameter<bool>("enable_auto_parking");

  pub_velocity_ = create_publisher<VelocityReport>("/vehicle/status/velocity_status", 1);
  pub_steering_ = create_publisher<SteeringReport>("/vehicle/status/steering_status", 1);
  pub_route_state_ = create_publisher<RouteState>("/planning/route_state", 1);
  sub_control_ = create_subscription<Control>(
    "/system/stop_mode/control_cmd", 10, std::bind(&StopModeScript::onControl, this, _1));
  sub_gear_ = create_subscription<GearCommand>(
    "/system/stop_mode/gear_cmd", 10, std::bind(&StopModeScript::onGear, this, _1));
  timer_ =
    create_wall_timer(std::chrono::milliseconds(10), std::bind(&StopModeScript::onTick, this));

  step_start_ = now();
  std::printf(
    "stop_mode_script: started (stop hold %.2f m/s^2, auto parking %s)\n", stop_hold_acceleration_,
    enable_auto_parking_ ? "on" : "off");
}

// Every stop command: standstill at the stop-hold acceleration, the vehicle's
// steering angle held, whatever the vehicle does.
void StopModeScript::onControl(const Control & msg)
{
  if (finished_) {
    return;
  }
  if (
    msg.longitudinal.velocity != 0.0F ||
    std::fabs(msg.longitudinal.acceleration - stop_hold_acceleration_) > kEps ||
    msg.lateral.steering_tire_rotation_rate != 0.0F) {
    fail("the control command is not a stop at the stop-hold acceleration");
    return;
  }
  const bool held = std::fabs(msg.lateral.steering_tire_angle - kSteering) < kEps;
  if (steering_seen_ && !held) {
    fail("the control command does not hold the vehicle's steering angle");
    return;
  }
  steering_seen_ = steering_seen_ || held;
  if (steering_seen_) {
    ++controls_;
  }
}

void StopModeScript::onGear(const GearCommand & msg)
{
  if (finished_ || step_ == Step::Startup || step_ == Step::Done) {
    return;
  }
  ++gears_;
  const StepSpec s = spec(static_cast<std::uint8_t>(step_));
  if (msg.command != GearCommand::PARK && msg.command != GearCommand::NONE) {
    fail("a gear command other than PARK or NONE");
    return;
  }
  if (msg.command == s.gear) {
    if (!expected_gear_seen_) {
      expected_gear_seen_ = true;
      expected_gear_delay_ = (rclcpp::Time(msg.stamp) - step_start_).seconds();
      if (expected_gear_delay_ < s.min_delay - 1e-3) {
        fail("the gear changed before the standstill was held");
      }
    }
    return;
  }
  if (s.strict || expected_gear_seen_) {
    fail(
      msg.command == GearCommand::PARK ? "gear P while the vehicle is not at standstill"
                                       : "gear P dropped at standstill");
  }
}

void StopModeScript::publishInputs(const rclcpp::Time & now)
{
  if (publish_velocity_) {
    VelocityReport velocity;
    velocity.header.stamp = now;
    velocity.longitudinal_velocity = static_cast<float>(velocity_);
    pub_velocity_->publish(velocity);
  }

  SteeringReport steering;
  steering.stamp = now;
  steering.steering_tire_angle = static_cast<float>(kSteering);
  pub_steering_->publish(steering);

  RouteState route;
  route.stamp = now;
  route.state = route_state_;
  pub_route_state_->publish(route);
}

void StopModeScript::enter(const Step step, const rclcpp::Time & now)
{
  step_ = step;
  step_start_ = now;
  step_ticks_ = 0;
  controls_ = 0;
  gears_ = 0;
  expected_gear_seen_ = false;
  expected_gear_delay_ = 0.0;
  switch (step) {
    case Step::Moving:
      velocity_ = 3.0;
      break;
    case Step::Creeping:
      velocity_ = 0.01;
      break;
    case Step::Standstill:
      velocity_ = 0.0;
      break;
    case Step::RouteSet:
      route_state_ = RouteState::SET;
      break;
    case Step::Arrived:
      route_state_ = RouteState::ARRIVED;
      break;
    case Step::MovingAgain:
      velocity_ = 1.0;
      break;
    case Step::StandstillAgain:
      velocity_ = 0.0;
      break;
    case Step::StatusLost:
      publish_velocity_ = false;
      break;
    default:
      break;
  }
}

void StopModeScript::fail(const char * what)
{
  std::printf(
    "stop_mode_script: FAIL at step %s: %s (%u controls, %u gears this step)\n",
    spec(static_cast<std::uint8_t>(step_)).name, what, controls_, gears_);
  finished_ = true;
}

void StopModeScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  const double elapsed = (now - step_start_).seconds();
  ++step_ticks_;

  if (step_ == Step::Startup) {
    if (!enable_auto_parking_) {
      fail("enable_auto_parking is off in I5's parameter file");
      return;
    }
    if (steering_seen_ && controls_ > 0) {
      std::printf("stop_mode_script: I5 commands a stop, no localization input\n");
      enter(Step::Moving, now);
    } else if (elapsed > kStartupTimeout) {
      fail("I5 never sent a stop command holding the vehicle's steering angle");
      return;
    }
    publishInputs(now);
    return;
  }

  const StepSpec s = spec(static_cast<std::uint8_t>(step_));
  bool next = false;
  if (s.strict) {
    if (step_ticks_ >= kMovingTicks) {
      if (controls_ < kMinControls || !expected_gear_seen_) {
        fail("I5 stopped commanding");
        return;
      }
      next = true;
    }
  } else if (expected_gear_seen_) {
    next = elapsed >= expected_gear_delay_ + kHoldTicks * 0.01;
  } else if (elapsed > kReactionTimeout) {
    fail(s.gear == GearCommand::PARK ? "no gear P at standstill" : "gear P never dropped");
    return;
  }

  if (next) {
    if (s.strict) {
      std::printf(
        "stop_mode_script: %s: gear NONE throughout, %u controls, %u gears\n", s.name, controls_,
        gears_);
    } else {
      std::printf(
        "stop_mode_script: %s: gear %s after %.0f ms, %u controls, %u gears\n", s.name,
        s.gear == GearCommand::PARK ? "P" : "NONE", expected_gear_delay_ * 1000.0, controls_,
        gears_);
    }
    if (step_ == Step::StatusLost) {
      step_ = Step::Done;
      std::printf("stop_mode_script: PASS\n");
      finished_ = true;
      return;
    }
    enter(static_cast<Step>(static_cast<std::uint8_t>(step_) + 1), now);
  }
  publishInputs(now);
}

}  // namespace autoware::safety_island_test_harness
