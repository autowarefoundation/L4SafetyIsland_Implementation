cmake_minimum_required(VERSION 3.8)
project(autoware_control_command_gate)

find_package(autoware_cmake REQUIRED)
autoware_package()

ament_auto_add_library(${PROJECT_NAME} SHARED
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
target_include_directories(${PROJECT_NAME} PRIVATE
  "src"
  "src/stopgap"
)

autoware_agnocast_wrapper_register_node(${PROJECT_NAME}
  PLUGIN "autoware::control_command_gate::ControlCmdGate"
  EXECUTABLE "control_command_gate_node"
  AGNOCAST_EXECUTOR CallbackIsolatedAgnocastExecutor
  ROS2_EXECUTOR SingleThreadedExecutor
)

if(BUILD_TESTING)
endif()

ament_auto_package(INSTALL_TO_SHARE config)
