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

#include "autoware/safety_island_test_harness/vehicle_state_script.hpp"

#include <chrono>
#include <cmath>
#include <cstdio>
#include <functional>

namespace autoware::safety_island_test_harness
{

using autoware_safety_island_msgs::msg::FaultEvent;
using autoware_vehicle_msgs::msg::VelocityReport;
using nav_msgs::msg::Odometry;
using sensor_msgs::msg::Imu;

namespace
{
// The HPC reference's Data ID, as the bringup's launch/interfaces.contract.yaml
// states it.
constexpr std::uint16_t kReferenceDataId = 0x0103;

// A stamp further than this from the script's clock is not ROS time
// (a monotonic clock since boot reads years off).
constexpr double kStampSlack = 1.0;
constexpr double kSpeed = 5.0;
constexpr double kTick = 0.01;
// The reference position walks sideways at this rate in the last phase, so
// that it passes N4's 1 m bound within one 1 s check window.
constexpr double kWalkRate = 2.0;
// Generous: a host run measures no timing (docs/testing.md); the bounds only
// turn a missing reaction into a FAIL instead of a hang.
constexpr double kSilenceTimeout = 5.0;
constexpr std::uint32_t kPhaseTicks = 300;
// The index of yaw rate in a 6x6 twist covariance, and of x in a pose one.
constexpr std::size_t kYawRate = 35;
constexpr std::size_t kX = 0;

enum Phase : std::size_t { kAgreeing, kImuLost, kWalking, kPhaseCount };
const char * const kPhaseNames[] = {"agreeing reference", "IMU lost", "reference walking"};

double variance(double sd_thousandths)
{
  const double sd = sd_thousandths * 1.0e-3;
  return sd * sd;
}

bool near(double a, double b)
{
  return std::fabs(a - b) <= 1.0e-9 + 1.0e-6 * std::fabs(b);
}
}  // namespace

VehicleStateScript::VehicleStateScript(rclcpp::NodeHandle handle)
: rclcpp::Node(handle, "vehicle_state_script")
{
  using std::placeholders::_1;
  ::setvbuf(stdout, nullptr, _IONBF, 0);

  imu_yaw_rate_variance_ = variance(declare_parameter<int>("imu_yaw_rate_sd_mradps"));
  chassis_yaw_rate_variance_ = variance(declare_parameter<int>("chassis_yaw_rate_sd_mradps"));

  pub_velocity_ = create_publisher<VelocityReport>("/vehicle/status/velocity_status", 1);
  pub_imu_ = create_publisher<Imu>("/si/sensing/imu", 1);
  pub_reference_ =
    CompanionPublisher<Odometry>(*this, "/localization/kinematic_state", kReferenceDataId);
  sub_ego_ = create_subscription<Odometry>(
    "/si/ego/kinematic_state", 1, std::bind(&VehicleStateScript::onEgo, this, _1));
  sub_fault_ = create_subscription<FaultEvent>(
    "/si/internal/fault_event", 1, std::bind(&VehicleStateScript::onFault, this, _1));
  timer_ =
    create_wall_timer(std::chrono::milliseconds(10), std::bind(&VehicleStateScript::onTick, this));

  last_ego_ = now();
  std::printf("vehicle_state_script: started\n");
}

void VehicleStateScript::advance()
{
  x_ += kSpeed * kTick;
  if (phase_ == kWalking) {
    walk_ += kWalkRate * kTick;
  }
}

void VehicleStateScript::onTick()
{
  if (finished_) {
    return;
  }
  const rclcpp::Time now = this->now();
  if ((now - last_ego_).seconds() > kSilenceTimeout) {
    fail("no ego state from N4");
    return;
  }
  advance();
  ++ticks_;

  VelocityReport velocity;
  velocity.header.stamp = now;
  velocity.longitudinal_velocity = static_cast<float>(kSpeed);
  pub_velocity_->publish(velocity);

  if (phase_ == kAgreeing) {
    Imu imu;
    imu.header.stamp = now;
    pub_imu_->publish(imu);
  }

  if (ticks_ % 2 == 0) {
    Odometry reference;
    reference.header.stamp = now;
    reference.header.frame_id = "map";
    reference.pose.pose.position.x = x_;
    reference.pose.pose.position.y = walk_;
    reference.pose.pose.orientation.w = 1.0;
    reference.pose.covariance[kX] = 0.01;
    reference.pose.covariance[7] = 0.01;
    reference.pose.covariance[kYawRate] = 0.0001;
    reference.twist.twist.linear.x = kSpeed;
    pub_reference_.publish(reference);
  }
}

void VehicleStateScript::onFault(const FaultEvent & msg)
{
  if (finished_ || msg.source != 4) {
    return;
  }
  if (std::abs((now() - rclcpp::Time(msg.stamp)).seconds()) > kStampSlack) {
    fail("N4's FaultEvent's stamp is not ROS time");
    return;
  }
  if (phase_ != kWalking) {
    fail("a fault from N4 before the reference walked");
    return;
  }
  if (
    msg.code != FaultEvent::CODE_ODOMETRY_DIVERGED ||
    msg.severity != FaultEvent::SEVERITY_DEGRADE) {
    fail("N4's fault is not ODOMETRY_DIVERGED at DEGRADE");
    return;
  }
  if (diverged_) {
    fail("ODOMETRY_DIVERGED raised twice");
    return;
  }
  diverged_ = true;
  std::printf("vehicle_state_script: ODOMETRY_DIVERGED at a walk of %.2f m\n", walk_);
}

void VehicleStateScript::onEgo(const Odometry & msg)
{
  if (finished_) {
    return;
  }
  last_ego_ = now();
  ++phase_ticks_;
  const double yaw_rate_variance = msg.twist.covariance[kYawRate];
  const double x_error = std::fabs(msg.pose.pose.position.x - x_);

  bool done = false;
  switch (phase_) {
    case kAgreeing:
      done = phase_ticks_ > 50 && x_error < 0.2 && msg.pose.covariance[kX] < 0.1 &&
             near(yaw_rate_variance, imu_yaw_rate_variance_);
      break;
    case kImuLost:
      done = phase_ticks_ > 10 && near(yaw_rate_variance, chassis_yaw_rate_variance_) &&
             chassis_yaw_rate_variance_ > imu_yaw_rate_variance_;
      break;
    case kWalking:
      // After the divergence the island keeps the vehicle's own track: its
      // lateral position stays below the reference's.
      done = diverged_ && phase_ticks_ > 10 && walk_ > 1.5 &&
             std::fabs(msg.pose.pose.position.y) < walk_ - 0.5 && x_error < 0.5;
      break;
    default:
      return;
  }
  if (done) {
    std::printf(
      "vehicle_state_script: %s: yaw-rate variance %g after %u ego state(s)\n", kPhaseNames[phase_],
      yaw_rate_variance, static_cast<unsigned>(phase_ticks_));
    phase_ticks_ = 0;
    if (++phase_ == kPhaseCount) {
      std::printf("vehicle_state_script: PASS\n");
      finished_ = true;
    }
  } else if (phase_ticks_ > kPhaseTicks) {
    fail(kPhaseNames[phase_]);
  }
}

void VehicleStateScript::fail(const char * what)
{
  if (finished_) {
    return;
  }
  std::printf("vehicle_state_script: FAIL in phase %u: %s\n", static_cast<unsigned>(phase_), what);
  finished_ = true;
}

}  // namespace autoware::safety_island_test_harness
