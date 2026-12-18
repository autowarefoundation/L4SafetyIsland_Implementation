## On the safety island

A dependency of the trajectory follower (`I9`-`I12`); see
[autoware_trajectory_follower_node](../autoware_trajectory_follower_node/README.md#on-the-safety-island).

### Changes from upstream

| Change                                                                                   | Why                                                                                                             |
| :--------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------- |
| `include/.../visibility_control.hpp`: `__ARM_EABI__` takes the GCC branch                | RTOS: the Cortex-R52 build is neither Linux nor macOS and stopped at `#error "Unsupported Build Configuration"` |
| `OSQPInterface::updateTimeLimit()`, as `updateMaxIter()` for OSQP's `time_limit` setting | `I10`'s time budget (design V1.0 section 4.2, issue #2)                                                         |
