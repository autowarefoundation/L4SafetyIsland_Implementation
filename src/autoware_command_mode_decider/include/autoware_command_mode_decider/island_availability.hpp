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

#ifndef AUTOWARE_COMMAND_MODE_DECIDER__ISLAND_AVAILABILITY_HPP_
#define AUTOWARE_COMMAND_MODE_DECIDER__ISLAND_AVAILABILITY_HPP_

#include <autoware_command_mode_types/modes.hpp>

#include <array>
#include <cstddef>
#include <cstdint>

// The safety island's static decision table (design V1.0 sections 4.1 and
// 10.4): which command modes N3's island mode and N8's fault verdict admit.
// It takes the place of the command mode availability that Autoware's
// diagnostic graph publishes; the decider picks among the admitted modes in
// its fixed rank order (README.md, "Decision table").
namespace autoware::command_mode_decider::island
{

namespace modes = autoware::command_mode_types::modes;

// Bit per command mode of autoware_command_mode_types/modes.hpp.
constexpr std::uint8_t kStop = 1U << 0U;
constexpr std::uint8_t kAutonomous = 1U << 1U;
constexpr std::uint8_t kLocal = 1U << 2U;
constexpr std::uint8_t kRemote = 1U << 3U;
constexpr std::uint8_t kEmergencyStop = 1U << 4U;
constexpr std::uint8_t kComfortableStop = 1U << 5U;
constexpr std::uint8_t kPullOver = 1U << 6U;

// IslandMode.mode (MODE_BOOT .. MODE_SAFE_STOP) and FaultVerdict.severity
// (SEVERITY_NONE .. SEVERITY_BLACKOUT).
constexpr std::size_t kIslandModes = 11;
constexpr std::size_t kSeverities = 4;
// IslandMode.MODE_SAFE_STOP.
constexpr std::size_t kSafeStop = 10;

// The emergency stop is admitted in every row: B4 has no precondition
// (design V1.0 section 3.2). In SAFE_STOP the vehicle is at standstill and I5
// secures it, in every severity: B4 ends there (design V1.0 sections 3.1 and
// 3.2). The fallback modes (pull over, comfortable stop)
// and the external ones (local, remote) have no island source yet and are
// admitted nowhere.
constexpr std::uint8_t kParked = kStop | kEmergencyStop;
constexpr std::uint8_t kDriving = kAutonomous | kStop | kEmergencyStop;
constexpr std::uint8_t kFloor = kEmergencyStop;

// Rows: island mode. Columns: NONE, DEGRADE, HPC_LOST, BLACKOUT.
constexpr std::array<std::array<std::uint8_t, kSeverities>, kIslandModes> kTable = {{
  {kParked, kParked, kParked, kFloor},   // BOOT
  {kParked, kParked, kParked, kFloor},   // SELF_TEST
  {kParked, kParked, kParked, kFloor},   // STANDBY
  {kDriving, kDriving, kFloor, kFloor},  // ADS_ACTIVE
  {kDriving, kDriving, kFloor, kFloor},  // DEGRADED (B1: the HPC still drives)
  {kFloor, kFloor, kFloor, kFloor},      // LANE_KEEP_HOLD (B2)
  {kFloor, kFloor, kFloor, kFloor},      // MRM_PREPARE (B3)
  {kFloor, kFloor, kFloor, kFloor},      // MRM_EXECUTE (B3)
  {kFloor, kFloor, kFloor, kFloor},      // MRM_COMPLETE
  {kFloor, kFloor, kFloor, kFloor},      // EMERGENCY_STOP (B4)
  {kParked, kParked, kParked, kParked},  // SAFE_STOP
}};

constexpr std::uint8_t bit(std::uint16_t mode)
{
  switch (mode) {
    case modes::stop:
      return kStop;
    case modes::autonomous:
      return kAutonomous;
    case modes::local:
      return kLocal;
    case modes::remote:
      return kRemote;
    case modes::emergency_stop:
      return kEmergencyStop;
    case modes::comfortable_stop:
      return kComfortableStop;
    case modes::pull_over:
      return kPullOver;
    default:
      return 0U;
  }
}

// An island mode or severity out of range admits the emergency stop only.
constexpr bool available(std::uint16_t mode, std::uint8_t island_mode, std::uint8_t severity)
{
  const std::uint8_t row =
    (island_mode < kIslandModes && severity < kSeverities) ? kTable[island_mode][severity] : kFloor;
  return (row & bit(mode)) != 0U;
}

// The table's invariants, checked when it is compiled.
constexpr bool every_row_admits_emergency_stop()
{
  for (const auto & row : kTable) {
    for (const auto cell : row) {
      if ((cell & kEmergencyStop) == 0U) return false;
    }
  }
  return true;
}

constexpr bool blackout_admits_emergency_stop_only()
{
  for (std::size_t m = 0; m < kIslandModes; ++m) {
    const std::uint8_t cell = kTable[m][kSeverities - 1];
    if (m == kSafeStop) {
      if ((cell & static_cast<std::uint8_t>(~kParked)) != 0U) return false;
    } else if (cell != kEmergencyStop) {
      return false;
    }
  }
  return true;
}

// A more severe verdict never admits a mode a less severe one does not.
constexpr bool severity_only_narrows()
{
  for (const auto & row : kTable) {
    for (std::size_t s = 1; s < kSeverities; ++s) {
      if ((row[s] & static_cast<std::uint8_t>(~row[s - 1])) != 0U) return false;
    }
  }
  return true;
}

static_assert(every_row_admits_emergency_stop(), "B4 has no precondition");
static_assert(
  blackout_admits_emergency_stop_only(), "a blackout leaves B4 only, and I5 securing in SAFE_STOP");
static_assert(severity_only_narrows(), "a worse verdict never widens the admitted modes");

}  // namespace autoware::command_mode_decider::island

#endif  // AUTOWARE_COMMAND_MODE_DECIDER__ISLAND_AVAILABILITY_HPP_
