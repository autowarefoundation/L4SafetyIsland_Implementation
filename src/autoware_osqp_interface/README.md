## On the safety island

A dependency of the trajectory follower (`I9`-`I12`); see
[autoware_trajectory_follower_node](../autoware_trajectory_follower_node/README.md#on-the-safety-island).

### Changes from upstream

| Change                                                                    | Why                                                                                                             |
| :------------------------------------------------------------------------ | :-------------------------------------------------------------------------------------------------------------- |
| `include/.../visibility_control.hpp`: `__ARM_EABI__` takes the GCC branch | RTOS: the Cortex-R52 build is neither Linux nor macOS and stopped at `#error "Unsupported Build Configuration"` |
