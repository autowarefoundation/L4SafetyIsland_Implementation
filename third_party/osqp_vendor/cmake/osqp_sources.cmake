# osqp_vendor_add_library(<target>): OSQP 0.6.2 with QDLDL and AMD, built from
# the submodule osqp/ as ROS's osqp_vendor 0.2.0 builds it (double, 64-bit
# c_int), with patches/*.patch applied to a copy in the build directory; the
# submodule is never edited. PROFILING is on with OSQP_CUSTOM_TIMER
# (patches/osqp-custom-timer.patch): OSQP's timer, and so its time_limit
# setting, reads osqp_timer_now_ns(), which the caller links in. PRINTING and
# CTRLC are off: the island has no console and no signals. Shared by the
# package (CMakeLists.txt) and the host test (test/CMakeLists.txt).

get_filename_component(OSQP_VENDOR_ROOT "${CMAKE_CURRENT_LIST_DIR}/.." ABSOLUTE)

function(osqp_vendor_add_library target)
  find_program(OSQP_VENDOR_PATCH_EXECUTABLE patch REQUIRED)
  set(_osqp "${OSQP_VENDOR_ROOT}/osqp")
  set(_qdldl "${_osqp}/lin_sys/direct/qdldl")
  if(NOT EXISTS "${_qdldl}/qdldl_sources/src/qdldl.c")
    message(FATAL_ERROR "osqp_vendor: the osqp submodule is not checked out; run scripts/init_third_party.sh")
  endif()
  set(_stage "${CMAKE_CURRENT_BINARY_DIR}/osqp-patched")
  set(_gen "${CMAKE_CURRENT_BINARY_DIR}/include/osqp")

  file(REMOVE_RECURSE "${_stage}" "${_gen}")
  file(COPY "${_osqp}/include" "${_osqp}/src" DESTINATION "${_stage}")
  file(GLOB _patches "${OSQP_VENDOR_ROOT}/patches/*.patch")
  list(SORT _patches)
  foreach(_p IN LISTS _patches)
    execute_process(
      COMMAND "${OSQP_VENDOR_PATCH_EXECUTABLE}" -p1 --batch --forward --quiet -d "${_stage}" -i "${_p}"
      RESULT_VARIABLE _rc)
    if(NOT _rc EQUAL 0)
      message(FATAL_ERROR "osqp_vendor: ${_p} does not apply to the osqp submodule")
    endif()
  endforeach()
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${_patches})

  set(DLONG ON)
  set(PROFILING ON)
  configure_file("${_osqp}/configure/osqp_configure.h.in" "${_gen}/osqp_configure.h" @ONLY)
  set(QDLDL_INT_TYPE "long long")
  set(QDLDL_INT_TYPE_MAX "LLONG_MAX")
  set(QDLDL_FLOAT_TYPE "double")
  set(QDLDL_BOOL_TYPE "unsigned char")
  configure_file("${_qdldl}/qdldl_sources/configure/qdldl_types.h.in"
    "${CMAKE_CURRENT_BINARY_DIR}/include/qdldl/qdldl_types.h" @ONLY)
  file(GLOB _headers "${_stage}/include/*.h")
  file(COPY ${_headers} DESTINATION "${_gen}")

  set(_src "${_stage}/src")
  set(_amd "${_qdldl}/amd/src")
  add_library(${target} STATIC
    "${_src}/auxil.c" "${_src}/error.c" "${_src}/kkt.c" "${_src}/lin_alg.c"
    "${_src}/lin_sys.c" "${_src}/osqp.c" "${_src}/polish.c" "${_src}/proj.c"
    "${_src}/scaling.c" "${_src}/util.c" "${_src}/cs.c"
    "${_qdldl}/qdldl_interface.c"
    "${_qdldl}/qdldl_sources/src/qdldl.c"
    "${_amd}/amd_1.c" "${_amd}/amd_2.c" "${_amd}/amd_aat.c" "${_amd}/amd_control.c"
    "${_amd}/amd_defaults.c" "${_amd}/amd_info.c" "${_amd}/amd_order.c"
    "${_amd}/amd_post_tree.c" "${_amd}/amd_postorder.c" "${_amd}/amd_preprocess.c"
    "${_amd}/amd_valid.c" "${_amd}/SuiteSparse_config.c")
  target_include_directories(${target}
    PUBLIC "${_gen}"
    PRIVATE
      "${CMAKE_CURRENT_BINARY_DIR}/include/qdldl"
      "${_qdldl}"
      "${_qdldl}/qdldl_sources/include"
      "${_qdldl}/amd/include")
  target_compile_definitions(${target} PUBLIC OSQP_CUSTOM_TIMER)
  set_target_properties(${target} PROPERTIES POSITION_INDEPENDENT_CODE ON)
  set(OSQP_VENDOR_INCLUDE_DIR "${_gen}" PARENT_SCOPE)
endfunction()
