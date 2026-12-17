cmake_minimum_required(VERSION 3.8)
project(autoware_command_mode_types)

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

if(BUILD_TESTING)
endif()

ament_auto_package()
