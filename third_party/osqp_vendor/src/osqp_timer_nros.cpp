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

// OSQP's timer on the island (patches/osqp-custom-timer.patch): monotonic
// nanoseconds from nano-ros's steady clock, so OSQP's time_limit setting
// works where the C library has no clock_gettime(CLOCK_MONOTONIC).

#include <rclcpp/clock.hpp>

#include <cstdint>

extern "C" uint64_t osqp_timer_now_ns(void)
{
  static const rclcpp::Clock steady(RCL_STEADY_TIME);
  return static_cast<uint64_t>(steady.now().nanoseconds());
}
