cmake_minimum_required(VERSION 3.14)
project(autoware_safety_island_test_harness)

find_package(ament_cmake_auto REQUIRED)
ament_auto_find_build_dependencies()

ament_auto_add_library(autoware_safety_island_test_harness STATIC
  src/actuator_supervisor_script.cpp
  src/command_mode_decider_script.cpp
  src/command_mode_switcher_script.cpp
  src/control_command_gate_script.cpp
  src/hpc_loss_script.cpp
  src/mrm_handler_script.cpp
  src/mrm_service_path_script.cpp
  src/route_state_script.cpp
  src/sensor_health_script.cpp
  src/safe_stop_park_script.cpp
  src/safety_gateway_script.cpp
  src/stop_mode_script.cpp
  src/time_quality_script.cpp
  src/vehicle_state_script.cpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::ActuatorSupervisorScript"
  EXECUTABLE actuator_supervisor_script
  HEADER autoware/safety_island_test_harness/actuator_supervisor_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::CommandModeDeciderScript"
  EXECUTABLE command_mode_decider_script
  HEADER autoware/safety_island_test_harness/command_mode_decider_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::CommandModeSwitcherScript"
  EXECUTABLE command_mode_switcher_script
  HEADER autoware/safety_island_test_harness/command_mode_switcher_script.hpp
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

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::RouteStateScript"
  EXECUTABLE route_state_script
  HEADER autoware/safety_island_test_harness/route_state_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::SensorHealthScript"
  EXECUTABLE sensor_health_script
  HEADER autoware/safety_island_test_harness/sensor_health_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::SafeStopParkScript"
  EXECUTABLE safe_stop_park_script
  HEADER autoware/safety_island_test_harness/safe_stop_park_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::SafetyGatewayScript"
  EXECUTABLE safety_gateway_script
  HEADER autoware/safety_island_test_harness/safety_gateway_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::StopModeScript"
  EXECUTABLE stop_mode_script
  HEADER autoware/safety_island_test_harness/stop_mode_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::TimeQualityScript"
  EXECUTABLE time_quality_script
  HEADER autoware/safety_island_test_harness/time_quality_script.hpp
)

nros_components_register_node(autoware_safety_island_test_harness
  PLUGIN "autoware::safety_island_test_harness::VehicleStateScript"
  EXECUTABLE vehicle_state_script
  HEADER autoware/safety_island_test_harness/vehicle_state_script.hpp
)

ament_auto_package()
