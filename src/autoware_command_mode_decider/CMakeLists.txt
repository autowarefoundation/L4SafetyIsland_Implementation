cmake_minimum_required(VERSION 3.8)
project(autoware_command_mode_decider)

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

ament_auto_add_library(${PROJECT_NAME} SHARED
  "src/plugin/plugin.cpp"
  "src/plugin/status.cpp"
  "src/plugins/command_mode_decider.cpp"
  "src/command_mode_decider_base.cpp"
)

# nano-ros gap (nano-ros #6930): the generated entry includes the registered
# header, so src/ is a public include directory.
target_include_directories(${PROJECT_NAME} PUBLIC
  "src"
)

# nano-ros gap (nano-ros #6930, #6931): its metadata probe finds a node only
# through nros_components_register_node, with the literal target and the
# header, and joins it to the launch node by the executable's name.
nros_components_register_node(autoware_command_mode_decider
  PLUGIN "autoware::command_mode_decider::CommandModeDeciderBase"
  EXECUTABLE command_mode_decider
  HEADER command_mode_decider_base.hpp
)

if(BUILD_TESTING)
endif()

ament_auto_package(INSTALL_TO_SHARE config)
