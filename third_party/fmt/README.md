# fmt

fmt 8.1.1, the submodule `fmt/` (<https://github.com/fmtlib/fmt>, tag
`8.1.1`). Licence: MIT (`fmt/LICENSE.rst`).

Why: the MPC and PID controllers and `autoware_utils_debug` format their
debug strings with `fmt::format`; nano-ros provides no fmt (nano-ros issue
4013). 8.1.1 is Ubuntu 22.04's `libfmt-dev`.

`CMakeLists.txt` builds `fmt/src/format.cc` into `fmt::fmt`. `os.cc` (files,
pipes) is not built: nothing on the island uses it.
