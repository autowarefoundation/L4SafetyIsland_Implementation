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

#include "autoware/safety_island_test_harness/control_command_gate_script.hpp"

#include <cmath>
#include <cstdio>
#include <functional>
#include <memory>
#include <string>
#include <utility>

namespace autoware::safety_island_test_harness
{

namespace
{
// The Data IDs of the main source's auxiliary commands, HPC interfaces, as
// the bringup's launch/interfaces.contract.yaml states them.
constexpr std::uint16_t kGearDataId = 0x0107;
constexpr std::uint16_t kTurnIndicatorsDataId = 0x0108;
constexpr std::uint16_t kHazardLightsDataId = 0x0109;

// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kStartupTimeout = 10.0;
constexpr double kReactionTimeout = 2.0;
constexpr double kResponseTimeout = 0.5;
constexpr double kSettle = 0.3;
constexpr double kObserve = 0.3;
// autoware_command_mode_types/sources.hpp; 22 is the island's fallback.
constexpr std::uint16_t kBuiltin = 1;
constexpr std::uint16_t kStop = 11;
constexpr std::uint16_t kMain = 12;
constexpr std::uint16_t kLocal = 13;
constexpr std::uint16_t kRemote = 14;
constexpr std::uint16_t kEmergencyStop = 21;
constexpr std::uint16_t kFallback = 22;
constexpr std::uint16_t kUnknown = 99;
// The connected sources, selected in design V1.0 section 10.4 order: nominal
// (1), emergency stop (4); then I5's stop source.
constexpr std::size_t kMainIndex = 0;
// Reserved (no publisher) and unknown sources: the gate must refuse them.
constexpr std::uint16_t kRefused[] = {kLocal, kRemote, kFallback, kUnknown};
constexpr std::size_t kRefusedCount = sizeof(kRefused) / sizeof(kRefused[0]);
constexpr float kMainSteering = 0.3F;
// Far outside every filter limit.
constexpr float kExcessVelocity = 40.0F;
constexpr float kExcessAcceleration = 10.0F;
constexpr float kExcessJerk = 100.0F;
constexpr float kExcessSteering = 2.0F;
constexpr float kExcessSteeringRate = 5.0F;
// Float32 on the wire.
constexpr double kEps = 1e-3;
}  // namespace

using autoware_vehicle_msgs::msg::ControlModeReport;
using autoware_vehicle_msgs::msg::SteeringReport;

ControlCommandGateScript::ControlCommandGateScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "control_command_gate_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  // The gate's own values, from its parameter file (the test launch file
  // passes it).
  builtin_acceleration_ = declare_parameter<double>("builtin_emergency_acceleration");
  nominal_ = readLimits("nominal_filter.");
  transition_ = readLimits("transition_filter.");

  // Only the main source's auxiliary commands are HPC interfaces, sent with
  // their companion frames; the island's own sources are plain.
  const auto add_source = [this](
                            std::uint16_t id, const char * name, const std::string & prefix,
                            const std::string & control, float acceleration, std::uint8_t gear) {
    const bool hpc = id == kMain;
    Source source{id, name, acceleration, gear, nullptr, {}, {}, {}};
    source.control = create_publisher<Control>(control, 5);
    source.gear_pub =
      CompanionPublisher<GearCommand>(*this, prefix + "gear_cmd", hpc ? kGearDataId : 0);
    source.turn_indicators = CompanionPublisher<TurnIndicatorsCommand>(
      *this, prefix + "turn_indicators_cmd", hpc ? kTurnIndicatorsDataId : 0);
    source.hazard_lights = CompanionPublisher<HazardLightsCommand>(
      *this, prefix + "hazard_lights_cmd", hpc ? kHazardLightsDataId : 0);
    sources_.push_back(std::move(source));
  };
  sources_.reserve(3);
  add_source(
    kMain, "main", "/control/command/", "/control/trajectory_follower/control_cmd", 0.5F,
    GearCommand::DRIVE);
  add_source(
    kEmergencyStop, "emergency_stop", "/system/emergency/", "/system/emergency/control_cmd", -2.0F,
    GearCommand::LOW);
  add_source(
    kStop, "stop", "/system/stop_mode/", "/system/stop_mode/control_cmd", -1.0F, GearCommand::PARK);

  pub_kinematic_state_ = create_publisher<nav_msgs::msg::Odometry>("/si/ego/kinematic_state", 1);
  pub_acceleration_ =
    create_publisher<geometry_msgs::msg::AccelWithCovarianceStamped>("/si/ego/acceleration", 1);
  pub_steering_ = create_publisher<SteeringReport>("/vehicle/status/steering_status", 1);
  pub_control_mode_ = create_publisher<ControlModeReport>("/vehicle/status/control_mode", 1);

  sub_control_ = create_subscription<Control>(
    "/si/command/control_cmd", 10, std::bind(&ControlCommandGateScript::onControl, this, _1));
  sub_gear_ = create_subscription<GearCommand>(
    "/si/command/gear_cmd", 10, std::bind(&ControlCommandGateScript::onGear, this, _1));
  sub_turn_indicators_ = create_subscription<TurnIndicatorsCommand>(
    "/si/command/turn_indicators_cmd", 10,
    std::bind(&ControlCommandGateScript::onTurnIndicators, this, _1));
  sub_hazard_lights_ = create_subscription<HazardLightsCommand>(
    "/si/command/hazard_lights_cmd", 10,
    std::bind(&ControlCommandGateScript::onHazardLights, this, _1));
  sub_source_status_ = create_subscription<CommandSourceStatus>(
    "/si/internal/command_source/status", rclcpp::QoS(1).transient_local(),
    std::bind(&ControlCommandGateScript::onSourceStatus, this, _1));
  client_select_ = create_client<SelectCommandSource>("/si/internal/command_source/select");

  timer_ = create_wall_timer(
    std::chrono::milliseconds(10), std::bind(&ControlCommandGateScript::onTick, this));

  step_start_ = now();
  std::printf(
    "control_command_gate_script: started (built-in stop %.2f m/s^2; nominal filter: acc %.2f, "
    "jerk %.2f, steer %.2f, steer rate %.2f; transition filter: acc %.2f, jerk %.2f)\n",
    builtin_acceleration_, nominal_.lon_acc_lim, nominal_.lon_jerk_lim, nominal_.steer_cmd_lim,
    nominal_.steer_rate_lim, transition_.lon_acc_lim, transition_.lon_jerk_lim);
}

// The limits at a standstill: the scripted vehicle stands, so each filter
// uses the first value of each speed-dependent table.
ControlCommandGateScript::Limits ControlCommandGateScript::readLimits(const char * prefix)
{
  const std::string ns(prefix);
  declare_parameter<std::vector<double>>(ns + "reference_speed_points");
  Limits limits{};
  limits.vel_lim = declare_parameter<double>(ns + "vel_lim");
  limits.steer_cmd_lim = declare_parameter<std::vector<double>>(ns + "steer_cmd_lim").front();
  limits.steer_rate_lim =
    declare_parameter<std::vector<double>>(ns + "steer_rate_lim_for_steer_cmd").front();
  limits.lon_acc_lim =
    declare_parameter<std::vector<double>>(ns + "lon_acc_lim_for_lon_vel").front();
  limits.lon_jerk_lim =
    declare_parameter<std::vector<double>>(ns + "lon_jerk_lim_for_lon_acc").front();
  return limits;
}

void ControlCommandGateScript::onControl(const Control & msg)
{
  ++controls_;
  last_control_ = msg;
  have_last_control_ = true;
  // From a settle after the gate acknowledged the selection: a command
  // filtered before it may still be on its way.
  if (!limits_armed_ || (now() - limits_from_).seconds() < kSettle) {
    return;
  }
  if (step_ == Step::FilterNominal) {
    withinLimits(nominal_, "nominal");
  } else if (step_ == Step::FilterTransition) {
    withinLimits(transition_, "transition");
  }
}

void ControlCommandGateScript::onGear(const GearCommand & msg)
{
  ++gears_;
  last_gear_ = msg.command;
  if (step_ == Step::Selected || step_ == Step::Refused) {
    if (msg.command != sources_[selected_].gear) {
      ++foreign_gears_;
    }
  }
}

void ControlCommandGateScript::onTurnIndicators(const TurnIndicatorsCommand & msg)
{
  last_turn_indicators_ = msg.command;
}

void ControlCommandGateScript::onHazardLights(const HazardLightsCommand & msg)
{
  last_hazard_lights_ = msg.command;
}

void ControlCommandGateScript::onSourceStatus(const CommandSourceStatus & msg)
{
  source_status_ = msg.source;
  have_source_status_ = true;
}

void ControlCommandGateScript::publishSources(const rclcpp::Time & now)
{
  for (std::size_t k = 0; k < sources_.size(); ++k) {
    const Source & source = sources_[k];
    Control control;
    control.stamp = now;
    control.longitudinal.stamp = now;
    control.lateral.stamp = now;
    control.longitudinal.velocity = 0.0F;
    control.longitudinal.acceleration = source.acceleration;
    if (k == kMainIndex) {
      control.lateral.steering_tire_angle = kMainSteering;
      if (excess_) {
        control.longitudinal.velocity = kExcessVelocity;
        control.longitudinal.acceleration = kExcessAcceleration;
        control.longitudinal.jerk = kExcessJerk;
        control.lateral.steering_tire_angle = kExcessSteering;
        control.lateral.steering_tire_rotation_rate = kExcessSteeringRate;
      }
    }
    source.control->publish(control);

    GearCommand gear;
    gear.stamp = now;
    gear.command = source.gear;
    source.gear_pub.publish(gear);
    TurnIndicatorsCommand turn_indicators;
    turn_indicators.stamp = now;
    turn_indicators.command = TurnIndicatorsCommand::DISABLE;
    source.turn_indicators.publish(turn_indicators);
    HazardLightsCommand hazard_lights;
    hazard_lights.stamp = now;
    hazard_lights.command = HazardLightsCommand::DISABLE;
    source.hazard_lights.publish(hazard_lights);
  }
}

// A standing vehicle in autonomous mode, straight wheels.
void ControlCommandGateScript::publishVehicle(const rclcpp::Time & now)
{
  nav_msgs::msg::Odometry odometry;
  odometry.header.stamp = now;
  pub_kinematic_state_->publish(odometry);
  geometry_msgs::msg::AccelWithCovarianceStamped acceleration;
  acceleration.header.stamp = now;
  pub_acceleration_->publish(acceleration);
  SteeringReport steering;
  steering.stamp = now;
  pub_steering_->publish(steering);
  ControlModeReport control_mode;
  control_mode.stamp = now;
  control_mode.mode = ControlModeReport::AUTONOMOUS;
  pub_control_mode_->publish(control_mode);
}

bool ControlCommandGateScript::sendSelect(std::uint16_t source, bool transition)
{
  auto request = std::make_shared<SelectCommandSource::Request>();
  request->source = source;
  request->transition = transition;
  select_future_ = client_select_->async_send_request(std::move(request));
  select_pending_ = select_future_.valid();
  return select_pending_;
}

// 1: success, 0: refused, -1: no response yet.
int ControlCommandGateScript::takeSelectResponse()
{
  if (!select_pending_ || !select_future_.is_ready()) {
    return -1;
  }
  select_pending_ = false;
  SelectCommandSource::Response response;
  if (!select_future_.future.try_take(response).ok()) {
    return -1;
  }
  return response.status.success ? 1 : 0;
}

void ControlCommandGateScript::resetObservation()
{
  controls_ = 0;
  gears_ = 0;
  foreign_gears_ = 0;
}

bool ControlCommandGateScript::isBuiltinStop() const
{
  return have_last_control_ && std::fabs(last_control_.longitudinal.velocity) < kEps &&
         std::fabs(last_control_.longitudinal.acceleration - builtin_acceleration_) < kEps;
}

bool ControlCommandGateScript::withinLimits(const Limits & limits, const char * filter)
{
  const auto & c = last_control_;
  const char * what = nullptr;
  if (std::fabs(c.longitudinal.velocity) > limits.vel_lim + kEps) {
    what = "velocity";
  } else if (std::fabs(c.longitudinal.acceleration) > limits.lon_acc_lim + kEps) {
    what = "acceleration";
  } else if (std::fabs(c.longitudinal.jerk) > limits.lon_jerk_lim + kEps) {
    what = "jerk";
  } else if (std::fabs(c.lateral.steering_tire_angle) > limits.steer_cmd_lim + kEps) {
    what = "steering angle";
  } else if (std::fabs(c.lateral.steering_tire_rotation_rate) > limits.steer_rate_lim + kEps) {
    what = "steering rate";
  }
  if (what != nullptr) {
    std::printf(
      "control_command_gate_script: %s above the %s filter's limit: velocity %.3f, acceleration "
      "%.3f, jerk %.3f, steering %.3f, steering rate %.3f\n",
      what, filter, c.longitudinal.velocity, c.longitudinal.acceleration, c.longitudinal.jerk,
      c.lateral.steering_tire_angle, c.lateral.steering_tire_rotation_rate);
    fail("a command left the gate outside the filter limits");
    return false;
  }
  return true;
}

void ControlCommandGateScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf(
    "control_command_gate_script: FAIL at step %u: %s (source status %u, last acceleration %.3f, "
    "gear %u, hazard %u)\n",
    static_cast<unsigned>(step_), what, static_cast<unsigned>(source_status_),
    have_last_control_ ? last_control_.longitudinal.acceleration : 0.0F,
    static_cast<unsigned>(last_gear_), static_cast<unsigned>(last_hazard_lights_));
  finished_ = true;
}

void ControlCommandGateScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  const double elapsed = (now - step_start_).seconds();
  if (sources_on_) {
    publishSources(now);
    publishVehicle(now);
  }
  const auto next = [this, &now](Step step) {
    step_ = step;
    step_start_ = now;
  };

  switch (step_) {
    case Step::Builtin:
      // Nothing but the gate runs: no source, no vehicle state, no selection.
      if (isBuiltinStop() && elapsed > kSettle) {
        std::printf(
          "control_command_gate_script: built-in stop with no other node running (acceleration "
          "%.2f m/s^2)\n",
          last_control_.longitudinal.acceleration);
        sources_on_ = true;
        selecting_ = 0;
        next(Step::Select);
      } else if (elapsed > kStartupTimeout) {
        fail("no built-in stop from the gate alone");
      }
      return;

    case Step::Select: {
      if (!select_pending_ && elapsed > kSettle) {
        sendSelect(sources_[selecting_].id, false);
      }
      const int response = takeSelectResponse();
      if (response == 1) {
        selected_ = selecting_;
        next(Step::Selected);
      } else if (response == 0) {
        fail("the gate refused a connected source");
      } else if (select_pending_ && elapsed > kSettle + kResponseTimeout) {
        select_pending_ = false;
        step_start_ = now;
      } else if (elapsed > kStartupTimeout) {
        fail("no response to the source selection");
      }
      return;
    }

    case Step::Selected:
      if (elapsed < kSettle) {
        resetObservation();
        return;
      }
      if (elapsed < kSettle + kObserve) {
        return;
      }
      {
        const Source & source = sources_[selected_];
        if (!have_source_status_ || source_status_ != source.id) {
          fail("the source status does not name the selected source");
        } else if (controls_ == 0 || gears_ == 0) {
          fail("the selected source does not reach the output");
        } else if (foreign_gears_ != 0) {
          fail("a command of a source not selected reached the output");
        } else if (
          std::fabs(last_control_.longitudinal.acceleration - source.acceleration) > kEps) {
          fail("the output is not the selected source's control");
        } else {
          std::printf(
            "control_command_gate_script: source %s (%u) selected: %zu controls, %zu gear "
            "commands, all its own\n",
            source.name, static_cast<unsigned>(source.id), controls_, gears_);
          if (++selecting_ < sources_.size()) {
            next(Step::Select);
          } else {
            refusing_ = 0;
            next(Step::Refuse);
          }
        }
      }
      return;

    case Step::Refuse: {
      if (!select_pending_) {
        sendSelect(kRefused[refusing_], false);
      }
      const int response = takeSelectResponse();
      if (response == 0) {
        resetObservation();
        next(Step::Refused);
      } else if (response == 1) {
        fail("the gate selected a reserved or unknown source");
      } else if (elapsed > kResponseTimeout) {
        select_pending_ = false;
        step_start_ = now;
      }
      return;
    }

    case Step::Refused:
      if (elapsed < kObserve) {
        return;
      }
      if (source_status_ != sources_[selected_].id || foreign_gears_ != 0 || gears_ == 0) {
        fail("a refused source took the output");
        return;
      }
      std::printf(
        "control_command_gate_script: source %u refused; the output stays on %s\n",
        static_cast<unsigned>(kRefused[refusing_]), sources_[selected_].name);
      if (++refusing_ < kRefusedCount) {
        next(Step::Refuse);
      } else {
        excess_ = true;
        limits_armed_ = false;
        sendSelect(kMain, false);
        next(Step::FilterNominal);
      }
      return;

    case Step::FilterNominal:
    case Step::FilterTransition: {
      const bool transition = step_ == Step::FilterTransition;
      const Limits & limits = transition ? transition_ : nominal_;
      if (!limits_armed_) {
        const int response = takeSelectResponse();
        if (response == 1) {
          limits_armed_ = true;
          limits_from_ = now;
        } else if (response == 0) {
          fail("the gate refused main");
        } else if (elapsed > kReactionTimeout) {
          fail("no response to the selection of main");
        }
        return;
      }
      if ((now - limits_from_).seconds() < 3.0 * kSettle) {
        return;
      }
      // The input asks for far more than the limits: the output sits at them.
      if (
        std::fabs(last_control_.longitudinal.acceleration - limits.lon_acc_lim) > kEps ||
        std::fabs(last_control_.longitudinal.jerk - limits.lon_jerk_lim) > kEps ||
        std::fabs(last_control_.lateral.steering_tire_rotation_rate - limits.steer_rate_lim) >
          kEps) {
        fail("the filter did not hold the command at its limits");
        return;
      }
      std::printf(
        "control_command_gate_script: %s filter holds acceleration %.2f, jerk %.2f, steering rate "
        "%.2f (asked %.1f, %.1f, %.1f), steering %.3f, velocity %.3f\n",
        transition ? "transition" : "nominal", last_control_.longitudinal.acceleration,
        last_control_.longitudinal.jerk, last_control_.lateral.steering_tire_rotation_rate,
        kExcessAcceleration, kExcessJerk, kExcessSteeringRate,
        last_control_.lateral.steering_tire_angle, last_control_.longitudinal.velocity);
      limits_armed_ = false;
      if (transition) {
        excess_ = false;
        sendSelect(kMain, false);
        next(Step::Silence);
      } else {
        sendSelect(kMain, true);
        next(Step::FilterTransition);
      }
      return;
    }

    case Step::Silence:
      // Back to the nominal filter and a plain command, then every scripted
      // publisher stops.
      if (sources_on_) {
        takeSelectResponse();
        if (
          elapsed > 4.0 * kSettle &&
          std::fabs(last_control_.lateral.steering_tire_angle - kMainSteering) < kEps &&
          std::fabs(last_control_.longitudinal.velocity) < kEps) {
          held_steering_ = last_control_.lateral.steering_tire_angle;
          sources_on_ = false;
          step_start_ = now;
        } else if (elapsed > kStartupTimeout) {
          fail("main's plain command never came back through the gate");
        }
        return;
      }
      if (
        have_source_status_ && source_status_ == kBuiltin && isBuiltinStop() &&
        last_hazard_lights_ == HazardLightsCommand::ENABLE &&
        last_turn_indicators_ == TurnIndicatorsCommand::DISABLE &&
        last_gear_ == GearCommand::NONE) {
        if (std::fabs(last_control_.lateral.steering_tire_angle - held_steering_) > kEps) {
          fail("the built-in stop did not hold the steering angle");
          return;
        }
        std::printf(
          "control_command_gate_script: main silent, built-in stop after %.0f ms: acceleration "
          "%.2f m/s^2, steering held at %.3f rad, hazard lights on\n",
          elapsed * 1000.0, last_control_.longitudinal.acceleration,
          last_control_.lateral.steering_tire_angle);
        std::printf("control_command_gate_script: PASS\n");
        step_ = Step::Done;
        finished_ = true;
      } else if (elapsed > kReactionTimeout) {
        fail("no built-in stop after the selected source went silent");
      }
      return;

    case Step::Done:
      return;
  }
}

}  // namespace autoware::safety_island_test_harness
