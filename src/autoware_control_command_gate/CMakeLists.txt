cmake_minimum_required(VERSION 3.8)
project(autoware_control_command_gate)

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

ament_auto_add_library(autoware_control_command_gate SHARED
  "src/control_command_gate.cpp"
  "src/command/interface.cpp"
  "src/command/selector.cpp"
  "src/command/source.cpp"
  "src/command/builtin.cpp"
  "src/command/subscription.cpp"
  "src/command/publisher.cpp"
  "src/command/filter.cpp"
  "src/common/control_command_filter.cpp"
  "src/common/vehicle_status.cpp"
  "src/common/timeout_diagnostics.cpp"
  # Stop-gap: autoware_motion_utils is not on the island yet (README.md).
  "src/stopgap/autoware/motion_utils/vehicle/vehicle_state_checker.cpp"
)
# src/stopgap holds the Autoware headers the island does not have yet
# (README.md, "Deviations from Autoware").
target_include_directories(autoware_control_command_gate PUBLIC
  "src"
  "src/stopgap"
)

nros_components_register_node(autoware_control_command_gate
  PLUGIN "autoware::control_command_gate::ControlCmdGate"
  # nano-ros gap: the metadata probe names the node after the executable.
  EXECUTABLE control_command_gate
  HEADER control_command_gate.hpp
)

ament_auto_package(INSTALL_TO_SHARE config)
