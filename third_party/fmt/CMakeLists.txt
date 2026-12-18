cmake_minimum_required(VERSION 3.14)
project(fmt LANGUAGES CXX)

find_package(ament_cmake REQUIRED)

# fmt's compiled core (format.cc). os.cc (files, pipes) is not built: the
# island has no file system.
add_library(fmt_lib STATIC fmt/src/format.cc)
target_include_directories(fmt_lib PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/fmt/include")
target_compile_features(fmt_lib PUBLIC cxx_std_11)
set_target_properties(fmt_lib PROPERTIES POSITION_INDEPENDENT_CODE ON)
if(NOT TARGET fmt::fmt)
  add_library(fmt::fmt INTERFACE IMPORTED GLOBAL)
  target_link_libraries(fmt::fmt INTERFACE fmt_lib)
endif()
set(fmt_DIR "${CMAKE_CURRENT_SOURCE_DIR}/cmake" CACHE PATH "fmt 8.1.1 (third_party/fmt)" FORCE)

ament_export_libraries(fmt_lib)
ament_package()
