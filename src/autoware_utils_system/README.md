# autoware_utils_system

## Overview

The **autoware_utils** library is a comprehensive toolkit designed to facilitate the development of autonomous driving applications.
This package provides essential utilities for system.
It is extensively used in the Autoware project to handle common tasks such as performance monitoring and error handling.

## Design

- **`backtrace.hpp`**: Prints backtraces for debugging.
- **`lru_cache.hpp`**: Implements an LRU (Least Recently Used) cache.
- **`stop_watch.hpp`**: Measures elapsed time for profiling.

## On the safety island

This is `autoware_utils_system` 1.11.0 (Autoware 2.1.0), a dependency of the
trajectory follower (`I9`-`I12`); see
[autoware_trajectory_follower_node](../autoware_trajectory_follower_node/README.md#on-the-safety-island).

### Changes from upstream

| Change                                                                                        | Why                                                 |
| :-------------------------------------------------------------------------------------------- | :-------------------------------------------------- |
| `src/backtrace.cpp`: `print_backtrace()` does nothing where the C library has no `execinfo.h` | RTOS: newlib on the Cortex-R52 has no `backtrace()` |
