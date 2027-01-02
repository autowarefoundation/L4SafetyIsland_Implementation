# find_package(osqp) for the vendored OSQP 0.6.2: osqp::osqp is the
# osqp_vendor package's library, declared before any package that finds it.
# Its include directory is <build>/include/osqp, as the installed osqp's is.
set(osqp_FOUND TRUE)
set(osqp_VERSION "0.6.2")
