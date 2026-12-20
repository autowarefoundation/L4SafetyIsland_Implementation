cmake_minimum_required(VERSION 3.14)
project(autoware_mrm_handler)

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

ament_auto_add_library(autoware_mrm_handler SHARED
  src/mrm_handler/mrm_handler_core.cpp
)

nros_components_register_node(autoware_mrm_handler
  PLUGIN "autoware::mrm_handler::MrmHandler"
  EXECUTABLE mrm_handler
  HEADER autoware/mrm_handler/mrm_handler_core.hpp
  CALLBACK_GROUPS main
)

ament_auto_package(INSTALL_TO_SHARE
  config
)
