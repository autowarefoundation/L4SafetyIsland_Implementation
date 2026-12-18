# find_package(Eigen3) for the island's Eigen 3.4.0: upstream's target and
# variables, over the patched headers the eigen package's configure wrote.
if(NOT DEFINED EIGEN_PATCHED_INCLUDE_DIR)
  message(FATAL_ERROR "find_package(Eigen3): the eigen package has not been configured")
endif()
if(NOT TARGET Eigen3::Eigen)
  add_library(Eigen3::Eigen INTERFACE IMPORTED GLOBAL)
  set_target_properties(Eigen3::Eigen PROPERTIES
    INTERFACE_INCLUDE_DIRECTORIES "${EIGEN_PATCHED_INCLUDE_DIR}")
endif()
set(Eigen3_FOUND TRUE)
set(EIGEN3_FOUND TRUE)
set(EIGEN3_INCLUDE_DIR "${EIGEN_PATCHED_INCLUDE_DIR}")
set(EIGEN3_INCLUDE_DIRS "${EIGEN3_INCLUDE_DIR}")
set(EIGEN3_VERSION_STRING "3.4.0")
