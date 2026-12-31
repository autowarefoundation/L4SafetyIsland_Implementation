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

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__HPC_LOSS_SCRIPT_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__HPC_LOSS_SCRIPT_HPP_

#include "autoware/safety_island_test_harness/companion_publisher.hpp"

#include <rclcpp/rclcpp.hpp>

#include <autoware_adapi_v1_msgs/msg/mrm_state.hpp>
#include <autoware_adapi_v1_msgs/msg/operation_mode_state.hpp>
#include <autoware_safety_island_msgs/msg/fault_event.hpp>
#include <autoware_safety_island_msgs/msg/hpc_capability.hpp>
#include <autoware_safety_island_msgs/msg/hpc_heartbeat.hpp>
#include <autoware_safety_island_msgs/msg/island_mode.hpp>
#include <autoware_vehicle_msgs/msg/control_mode_report.hpp>
#include <nav_msgs/msg/odometry.hpp>
#include <tier4_system_msgs/msg/mrm_behavior_status.hpp>
#include <tier4_system_msgs/msg/operation_mode_availability.hpp>
#include <tier4_system_msgs/srv/operate_mrm.hpp>

#include <cstdint>

namespace autoware::safety_island_test_harness
{

// The D1 edge from N2 to I7 (docs/WP0-WP3-SafetyFloor.md section 5): scripts
// the HPC's heartbeat and capability vector, the other inputs of I7, and I6's
// OperateMrm server. The availability comes from N2 alone. Prints one PASS or
// FAIL line.
class HpcLossScript : public rclcpp::Node
{
public:
  explicit HpcLossScript(rclcpp::NodeHandle handle);

private:
  enum class Step : std::uint8_t {
    NeverSeenStopped,
    NeverSeenIslandStop,
    NeverSeenCancel,
    NeverSeenAutonomous,
    Qualifying,
    Nominal,
    HeartbeatStopped,
    Done
  };

  void onTick();
  void onAvailability(const tier4_system_msgs::msg::OperationModeAvailability & msg);
  void onFault(const autoware_safety_island_msgs::msg::FaultEvent & msg);
  void onMrmState(const autoware_adapi_v1_msgs::msg::MrmState & msg);
  void onOperate(
    const tier4_system_msgs::srv::OperateMrm::Request & request,
    tier4_system_msgs::srv::OperateMrm::Response & response);

  void publishHpc(const rclcpp::Time & now);
  void publishInputs(const rclcpp::Time & now);
  bool quietFor(std::uint32_t cycles, bool autonomous);
  bool stopped() const;
  bool canceled() const;
  void advance(Step next, const rclcpp::Time & now);
  void fail(const char * what);

  CompanionPublisher<autoware_safety_island_msgs::msg::HpcHeartbeat> pub_heartbeat_;
  CompanionPublisher<autoware_safety_island_msgs::msg::HpcCapability> pub_capability_;
  rclcpp::Publisher<autoware_safety_island_msgs::msg::IslandMode>::SharedPtr pub_island_mode_;
  rclcpp::Publisher<nav_msgs::msg::Odometry>::SharedPtr pub_odometry_;
  rclcpp::Publisher<autoware_vehicle_msgs::msg::ControlModeReport>::SharedPtr pub_control_mode_;
  CompanionPublisher<autoware_adapi_v1_msgs::msg::OperationModeState> pub_operation_mode_state_;
  rclcpp::Publisher<tier4_system_msgs::msg::MrmBehaviorStatus>::SharedPtr pub_emergency_status_;
  rclcpp::Subscription<tier4_system_msgs::msg::OperationModeAvailability>::SharedPtr
    sub_availability_;
  rclcpp::Subscription<autoware_safety_island_msgs::msg::FaultEvent>::SharedPtr sub_fault_;
  rclcpp::Subscription<autoware_adapi_v1_msgs::msg::MrmState>::SharedPtr sub_mrm_state_;
  rclcpp::Service<tier4_system_msgs::srv::OperateMrm>::SharedPtr srv_operate_;
  rclcpp::TimerBase::SharedPtr timer_;

  Step step_{Step::NeverSeenStopped};
  rclcpp::Time step_start_;
  bool finished_{false};

  // The scripted HPC and vehicle.
  bool hpc_up_{false};
  bool heartbeat_up_{false};
  std::uint32_t sequence_{0};
  std::uint32_t ticks_{0};
  std::uint8_t island_mode_{autoware_safety_island_msgs::msg::IslandMode::MODE_STANDBY};
  std::uint8_t operation_mode_{autoware_adapi_v1_msgs::msg::OperationModeState::STOP};

  // What N2 sent. Its messages count the P0 cycles: after a stall of the host
  // N2's timer fires once, so a count does not grow with the machine's load.
  // A step's availability and its faults carry one stamp, so the stamps, not
  // the counts, tell whether two messages are of one N2 step: the heartbeat
  // deadline also runs a step, between two ticks.
  bool have_availability_{false};
  bool autonomous_{false};
  rclcpp::Time availability_arrival_;
  std::uint32_t cycles_{0};
  builtin_interfaces::msg::Time loss_stamp_;
  std::uint32_t cycles_since_heartbeat_{0};
  std::uint32_t cycles_since_stall_;
  std::uint32_t stalls_{0};
  bool have_fault_{false};
  std::uint32_t fault_code_{autoware_safety_island_msgs::msg::FaultEvent::CODE_NONE};
  builtin_interfaces::msg::Time fault_stamp_;

  // What I7 did.
  bool have_mrm_state_{false};
  autoware_adapi_v1_msgs::msg::MrmState mrm_state_{};
  bool operating_{false};
  std::uint32_t input_ticks_{0};
  std::uint32_t operate_calls_{0};
  std::uint32_t call_cycles_{0};
  bool autonomous_at_call_{false};

  // The quiet stretch quietFor() counts.
  bool quiet_{true};
  std::uint32_t quiet_cycles_{0};
  std::uint32_t calls_at_quiet_start_{0};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__HPC_LOSS_SCRIPT_HPP_
