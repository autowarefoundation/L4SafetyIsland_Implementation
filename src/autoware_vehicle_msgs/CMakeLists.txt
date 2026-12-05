cmake_minimum_required(VERSION 3.14)
project(autoware_vehicle_msgs)

# ROS 2 (colcon) build, for the contract checker. nano-ros does not run this
# file: it generates the Rust and C++ types from the interface files.

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

rosidl_generate_interfaces(${PROJECT_NAME}
  msg/ControlModeReport.msg
  msg/GearCommand.msg
  msg/HazardLightsCommand.msg
  msg/TurnIndicatorsCommand.msg
  DEPENDENCIES
    builtin_interfaces
)

ament_auto_package()
