cmake_minimum_required(VERSION 3.14)
project(tier4_system_msgs)

# ROS 2 (colcon) build, for the contract checker. nano-ros does not run this
# file: it generates the Rust and C++ types from the interface files.

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

rosidl_generate_interfaces(${PROJECT_NAME}
  msg/EmergencyHoldingState.msg
  msg/MrmBehaviorStatus.msg
  msg/OperationModeAvailability.msg
  srv/OperateMrm.srv
  DEPENDENCIES
    autoware_common_msgs
    builtin_interfaces
)

ament_auto_package()
