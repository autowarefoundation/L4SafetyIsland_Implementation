cmake_minimum_required(VERSION 3.14)
project(autoware_safety_island_test_harness)

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

ament_auto_add_library(autoware_safety_island_test_harness STATIC
  src/control_command_gate_script.cpp
  src/hpc_loss_script.cpp
  src/mrm_handler_script.cpp
  src/mrm_service_path_script.cpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::ControlCommandGateScript"
  EXECUTABLE control_command_gate_script
  HEADER autoware/safety_island_test_harness/control_command_gate_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::HpcLossScript"
  EXECUTABLE hpc_loss_script
  HEADER autoware/safety_island_test_harness/hpc_loss_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::MrmHandlerScript"
  EXECUTABLE mrm_handler_script
  HEADER autoware/safety_island_test_harness/mrm_handler_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::MrmServicePathScript"
  EXECUTABLE mrm_service_path_script
  HEADER autoware/safety_island_test_harness/mrm_service_path_script.hpp
)

ament_auto_package()
