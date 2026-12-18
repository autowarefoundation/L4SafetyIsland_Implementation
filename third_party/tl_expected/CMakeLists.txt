cmake_minimum_required(VERSION 3.14)
project(tl_expected LANGUAGES CXX)

find_package(ament_cmake REQUIRED)

# Header-only: ament_package() exports include/, whose
# tl_expected/expected.hpp, where ROS's tl_expected package installs the
# header, includes the submodule's tl/expected.hpp.
ament_package()
