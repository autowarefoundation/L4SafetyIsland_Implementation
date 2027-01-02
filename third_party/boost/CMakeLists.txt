cmake_minimum_required(VERSION 3.14)
project(boost LANGUAGES CXX)

find_package(ament_cmake REQUIRED)

# Header-only. boost/ is the Boost superproject at boost-1.74.0 with only
# the library submodules libraries.txt names checked out
# (scripts/init_third_party.sh). Each library keeps its headers in
# libs/<name>/include; nothing is compiled.
file(STRINGS "${CMAKE_CURRENT_SOURCE_DIR}/libraries.txt" _libs REGEX "^libs/")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
  "${CMAKE_CURRENT_SOURCE_DIR}/libraries.txt")
set(_dirs "")
foreach(_lib IN LISTS _libs)
  set(_dir "${CMAKE_CURRENT_SOURCE_DIR}/boost/${_lib}/include")
  if(NOT IS_DIRECTORY "${_dir}")
    message(FATAL_ERROR
      "boost: ${_lib} is not checked out; run scripts/init_third_party.sh")
  endif()
  list(APPEND _dirs "${_dir}")
endforeach()

add_library(boost_headers INTERFACE)
target_include_directories(boost_headers SYSTEM INTERFACE ${_dirs})

ament_export_libraries(boost_headers)
ament_package()
