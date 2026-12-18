# osqp_vendor

OSQP 0.6.2 with its QDLDL submodule and the AMD ordering, the submodule
`osqp/` (<https://github.com/osqp/osqp>, tag `v0.6.2`, checked out
recursively). Licence: Apache-2.0 (`osqp/LICENSE`, `osqp/NOTICE`); QDLDL
Apache-2.0, AMD BSD-3-Clause (their `LICENSE` files under
`osqp/lin_sys/direct/qdldl/`).

Why: `autoware_osqp_interface` needs OSQP, and the MPC lateral controller
(`I10`) solves its QP with it. ROS's `osqp_vendor` 0.2.0 fetches OSQP 0.6.2
at configure time; an image build cannot.

`cmake/osqp_sources.cmake` builds `osqp::osqp` from a copy of the submodule
with `patches/*.patch` applied, double precision and 64-bit `c_int` (`DLONG`)
as `osqp_vendor` 0.2.0 has them, `PROFILING` on, and `PRINTING` and `CTRLC`
off (no console, no signals on the island). The pardiso loader is not built.

## Changes from upstream

| Change                                                                                                                                                                           | Why                                                                                                                                                    |
| :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `patches/osqp-custom-timer.patch`: with `OSQP_CUSTOM_TIMER`, `osqp_tic`/`osqp_toc` read `osqp_timer_now_ns()`; `src/osqp_timer_nros.cpp` answers it from nano-ros's steady clock | RTOS: OSQP's timer, which its `time_limit` setting needs, is Windows, macOS or `clock_gettime(CLOCK_MONOTONIC)`, and newlib on the Cortex-R52 has none |

## Test

`test/` builds the patched library on the host with a clock the test drives,
and checks that the iteration cap and the time limit each stop a solve
(`build-and-test`, job `third-party`):

```bash
cmake -S third_party/osqp_vendor/test -B build/osqp_vendor_test
cmake --build build/osqp_vendor_test && ctest --test-dir build/osqp_vendor_test
```
