# Host test of the vendored OSQP's bounds, outside nano-ros: the patched
# library (../cmake/osqp_sources.cmake) with a clock the test drives.
#   cmake -S third_party/osqp_vendor/test -B build/osqp_vendor_test
#   cmake --build build/osqp_vendor_test && ctest --test-dir build/osqp_vendor_test
cmake_minimum_required(VERSION 3.14)
project(osqp_vendor_test LANGUAGES C)

include("${CMAKE_CURRENT_SOURCE_DIR}/../cmake/osqp_sources.cmake")
osqp_vendor_add_library(osqp)

enable_testing()
add_executable(test_osqp_bounds test_osqp_bounds.c)
target_link_libraries(test_osqp_bounds PRIVATE osqp m)
add_test(NAME osqp_bounds COMMAND test_osqp_bounds)
