# tl_expected

tl::expected 1.2.0, the submodule `expected/`
(<https://github.com/TartanLlama/expected>, tag `v1.2.0`). Licence: CC0-1.0
(`expected/COPYING`).

Why: the trajectory follower's lateral and longitudinal controller
interfaces return `tl::expected`; nano-ros provides no `tl_expected`.

`include/tl_expected/expected.hpp`, where ROS's `tl_expected` package
installs the header, includes the submodule's `tl/expected.hpp`. ROS Humble's
copy also prints a deprecation `#pragma message`; this one does not.
