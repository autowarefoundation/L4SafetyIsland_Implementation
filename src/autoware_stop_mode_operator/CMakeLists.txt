cmake_minimum_required(VERSION 3.8)
project(autoware_stop_mode_operator)

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

ament_auto_add_library(${PROJECT_NAME} SHARED
  "src/stop_mode_operator.cpp"
  "src/continuous_condition.cpp"
)

# nano-ros gaps (README.md, "Changes from Autoware"): the image entry finds
# only a component registered with nros_components_register_node and its
# HEADER, and sizes it from the contract only when the executable is named
# after the node.
target_include_directories(${PROJECT_NAME} PUBLIC src)
nros_components_register_node(${PROJECT_NAME}
  PLUGIN "autoware::stop_mode_operator::StopModeOperator"
  EXECUTABLE stop_mode_operator
  HEADER stop_mode_operator.hpp
)

if(BUILD_TESTING)
endif()

ament_auto_package(INSTALL_TO_SHARE config)
