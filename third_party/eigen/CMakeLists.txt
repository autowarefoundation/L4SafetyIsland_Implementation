cmake_minimum_required(VERSION 3.14)
project(eigen LANGUAGES CXX)

find_package(ament_cmake REQUIRED)

# Header-only. The submodule eigen/ is never edited: configure copies its
# Eigen/ tree into the build directory and applies patches/*.patch there.
# A package that <depend>s on `eigen` links eigen::eigen; one that writes
# upstream's find_package(Eigen3) gets cmake/Eigen3Config.cmake through
# Eigen3_DIR, never a host Eigen.
find_program(EIGEN_PATCH_EXECUTABLE patch REQUIRED)
set(_inc "${CMAKE_CURRENT_BINARY_DIR}/include/eigen3")
file(GLOB _patches "${CMAKE_CURRENT_SOURCE_DIR}/patches/*.patch")
list(SORT _patches)
file(REMOVE_RECURSE "${_inc}")
file(COPY "${CMAKE_CURRENT_SOURCE_DIR}/eigen/Eigen" DESTINATION "${_inc}")
foreach(_p IN LISTS _patches)
  execute_process(
    COMMAND "${EIGEN_PATCH_EXECUTABLE}" -p1 --batch --forward --quiet -d "${_inc}" -i "${_p}"
    RESULT_VARIABLE _rc)
  if(NOT _rc EQUAL 0)
    message(FATAL_ERROR "eigen: ${_p} does not apply to the Eigen submodule")
  endif()
endforeach()
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${_patches})
set(EIGEN_PATCHED_INCLUDE_DIR "${_inc}" CACHE INTERNAL "The patched Eigen 3.4.0 headers")

add_library(eigen_headers INTERFACE)
target_include_directories(eigen_headers SYSTEM INTERFACE "${_inc}")
if(NOT TARGET Eigen3::Eigen)
  add_library(Eigen3::Eigen INTERFACE IMPORTED GLOBAL)
  target_link_libraries(Eigen3::Eigen INTERFACE eigen_headers)
endif()
set(Eigen3_DIR "${CMAKE_CURRENT_SOURCE_DIR}/cmake" CACHE PATH "Eigen 3.4.0 (third_party/eigen)" FORCE)

ament_export_libraries(eigen_headers)
ament_package()
