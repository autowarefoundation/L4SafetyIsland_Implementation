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

// The bounds I10 puts on OSQP (src/autoware_mpc_lateral_controller): the
// iteration cap stops a solve at max_iter, and the time limit stops it when
// osqp_timer_now_ns(), the clock patches/osqp-custom-timer.patch makes
// OSQP read, says the budget is spent. This test supplies that clock: every
// read advances it by a step the test sets.

#include "osqp.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint64_t g_now_ns = 0;
static uint64_t g_step_ns = 0;
static unsigned g_reads = 0;

uint64_t osqp_timer_now_ns(void)
{
  g_now_ns += g_step_ns;
  ++g_reads;
  return g_now_ns;
}

static int g_failures = 0;

static void expect(int ok, const char * what)
{
  printf("%s: %s\n", ok ? "PASS" : "FAIL", what);
  if (!ok) {
    ++g_failures;
  }
}

// OSQP's demo problem: minimize 1/2 x'Px + q'x subject to l <= Ax <= u.
static c_int solve(c_int max_iter, c_float time_limit, uint64_t step_ns, OSQPInfo * info)
{
  c_float P_x[3] = {4.0, 1.0, 2.0};
  c_int P_i[3] = {0, 0, 1};
  c_int P_p[3] = {0, 1, 3};
  c_float q[2] = {1.0, 1.0};
  c_float A_x[4] = {1.0, 1.0, 1.0, 1.0};
  c_int A_i[4] = {0, 1, 0, 2};
  c_int A_p[3] = {0, 2, 4};
  c_float l[3] = {1.0, 0.0, 0.0};
  c_float u[3] = {1.0, 0.7, 0.7};

  OSQPData data;
  data.n = 2;
  data.m = 3;
  data.P = csc_matrix(2, 2, 3, P_x, P_i, P_p);
  data.q = q;
  data.A = csc_matrix(3, 2, 4, A_x, A_i, A_p);
  data.l = l;
  data.u = u;

  OSQPSettings settings;
  osqp_set_default_settings(&settings);
  settings.verbose = 0;
  settings.max_iter = max_iter;
  settings.time_limit = time_limit;

  g_now_ns = 0;
  g_step_ns = step_ns;
  g_reads = 0;

  OSQPWorkspace * work = NULL;
  c_int status = OSQP_UNSOLVED;
  if (osqp_setup(&work, &data, &settings) == 0) {
    osqp_solve(work);
    status = work->info->status_val;
    *info = *work->info;
    osqp_cleanup(work);
  }
  free(data.P);
  free(data.A);
  return status;
}

int main(void)
{
  OSQPInfo info;

  c_int status = solve(4000, 0.0, 0, &info);
  expect(status == OSQP_SOLVED, "unbounded: the demo problem solves");
  expect(info.iter > 1, "unbounded: the solve takes more than one iteration");
  expect(g_reads > 0, "OSQP reads the clock osqp_timer_now_ns()");

  status = solve(1, 0.0, 0, &info);
  expect(status == OSQP_MAX_ITER_REACHED, "max_iter 1: the solve stops at the iteration cap");
  expect(info.iter == 1, "max_iter 1: exactly one iteration");

  // 1 ms per clock read against a 0.5 ms budget: spent at the first check.
  status = solve(4000, 0.0005, 1000000, &info);
  expect(status == OSQP_TIME_LIMIT_REACHED, "time_limit 0.5 ms: the solve stops at the budget");
  expect(info.run_time >= 0.0005, "time_limit 0.5 ms: the reported run time is past the budget");

  // The same clock with a budget the solve fits in.
  status = solve(4000, 10.0, 1000000, &info);
  expect(status == OSQP_SOLVED, "time_limit 10 s: the solve finishes within the budget");

  printf("%s\n", g_failures == 0 ? "PASS" : "FAIL");
  return g_failures == 0 ? 0 : 1;
}
