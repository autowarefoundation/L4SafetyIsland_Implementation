cmake_minimum_required(VERSION 3.14)
project(osqp_vendor LANGUAGES C CXX)

find_package(ament_cmake REQUIRED)
find_package(rclcpp REQUIRED)

include("${CMAKE_CURRENT_SOURCE_DIR}/cmake/osqp_sources.cmake")
osqp_vendor_add_library(osqp)

# OSQP's clock on the island: nano-ros's steady clock (src/osqp_timer_nros.cpp).
target_sources(osqp PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/src/osqp_timer_nros.cpp")
ament_target_dependencies(osqp rclcpp)

if(NOT TARGET osqp::osqp)
  add_library(osqp::osqp INTERFACE IMPORTED GLOBAL)
  target_link_libraries(osqp::osqp INTERFACE osqp)
  # autoware_osqp_interface reads it to find "osqp/osqp.h" one level up.
  set_target_properties(osqp::osqp PROPERTIES INTERFACE_INCLUDE_DIRECTORIES "${OSQP_VENDOR_INCLUDE_DIR}")
endif()
set(osqp_DIR "${CMAKE_CURRENT_SOURCE_DIR}/cmake" CACHE PATH "OSQP 0.6.2 (third_party/osqp_vendor)" FORCE)

ament_export_libraries(osqp)
ament_package()
