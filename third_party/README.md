# third_party

General-purpose libraries the ported Autoware packages (`I*`) link, as git
submodules wrapped in workspace packages. nano-ros ships no general-purpose
C++ library (nano-ros issue 4013): a project brings its own, and the board's
toolchain builds it. Each package is named after the rosdep key Autoware's
`package.xml` files use, so an unmodified `<depend>` resolves to it, and
declares the CMake names upstream finds it by.

| Package       | Submodule                                     | Version        | Licence    | Used by                                                  |
| :------------ | :-------------------------------------------- | :------------- | :--------- | :------------------------------------------------------- |
| `eigen`       | `eigen/eigen` (gitlab.com/libeigen/eigen)     | `3.4.0`        | MPL-2.0    | MPC, PID, interpolation, motion_utils, osqp_interface    |
| `osqp_vendor` | `osqp_vendor/osqp` (github.com/osqp/osqp)     | `v0.6.2`       | Apache-2.0 | `autoware_osqp_interface`, the MPC's OSQP solver (`I10`) |
| `fmt`         | `fmt/fmt` (github.com/fmtlib/fmt)             | `8.1.1`        | MIT        | MPC, PID, `autoware_utils_debug`                         |
| `tl_expected` | `tl_expected/expected` (TartanLlama/expected) | `v1.2.0`       | CC0-1.0    | the trajectory follower's controller interfaces          |
| `boost`       | `boost/boost` (github.com/boostorg/boost)     | `boost-1.74.0` | BSL-1.0    | `autoware_utils_geometry`, the trajectory follower node  |

The versions are the ones Autoware 2.1.0 builds against on Ubuntu 22.04 with
ROS 2 Humble (`libeigen3-dev`, `ros-humble-osqp-vendor`, `libfmt-dev`,
`ros-humble-tl-expected`, `libboost-dev`). Each licence is the submodule's
own file.

## Checking them out

```bash
scripts/init_third_party.sh
```

It checks out every submodule here, and of the Boost superproject only the
library submodules `boost/libraries.txt` names. `.gitmodules` marks Boost
`update = none`, so `git clone --recurse-submodules` and
`git submodule update --init --recursive` skip its 150 libraries.

## Rules

- Never edit a file in a submodule. A change is a `patches/*.patch` file of
  the wrapper package, applied at configure to a copy in the build directory,
  and listed in the package README with why.
- `pre-commit` does not lint the submodules (`.pre-commit-config.yaml`).
- Nothing in `crates/` depends on these packages.
- To move a library, check out the new tag in its submodule, update the table
  above and the package README, and build every image (`nros build --all`).
