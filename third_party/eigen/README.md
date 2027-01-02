# eigen

Eigen 3.4.0, the submodule `eigen/` (<https://gitlab.com/libeigen/eigen>, tag
`3.4.0`). Licence: MPL-2.0 (`eigen/COPYING.MPL2`).

Why: the MPC and PID controllers, `autoware_interpolation`,
`autoware_motion_utils` and `autoware_osqp_interface` include Eigen, and
nano-ros provides none (nano-ros issue 4013).

Configure copies `eigen/Eigen` to the build directory and applies
`patches/*.patch` there. A package that `<depend>`s on `eigen` links
`eigen::eigen`; one that calls upstream's `find_package(Eigen3)` reaches
`cmake/Eigen3Config.cmake`, which declares `Eigen3::Eigen` and
`EIGEN3_INCLUDE_DIR` over the patched copy.

## Changes from upstream

| Change                                                                                                     | Why                                                                                                       |
| :--------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------- |
| `patches/eigen-psincos-int32.patch`: `psincos_float` types its scratch buffer as the packet's integer type | RTOS: newlib on the Cortex-R52 defines `int32_t` as `long`; without it Eigen's NEON path does not compile |
