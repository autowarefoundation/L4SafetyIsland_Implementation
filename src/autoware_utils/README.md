# autoware_utils

This package is deprecated and kept for compatibility. Use separate packages for each feature instead.

- [autoware_utils_debug](../autoware_utils_debug/README.md)
- [autoware_utils_diagnostics](../autoware_utils_diagnostics/README.md)
- [autoware_utils_geometry](../autoware_utils_geometry/README.md)
- [autoware_utils_logging](../autoware_utils_logging/README.md)
- [autoware_utils_math](../autoware_utils_math/README.md)
- [autoware_utils_pcl](../autoware_utils_pcl/README.md)
- [autoware_utils_rclcpp](../autoware_utils_rclcpp/README.md)
- [autoware_utils_system](../autoware_utils_system/README.md)
- [autoware_utils_tf](../autoware_utils_tf/README.md)
- [autoware_utils_uuid](../autoware_utils_uuid/README.md)
- [autoware_utils_visualization](../autoware_utils_visualization/README.md)

## On the safety island

This is `autoware_utils` 1.11.0 (Autoware 2.1.0), a dependency of the
trajectory follower (`I9`-`I12`); see
[autoware_trajectory_follower_node](../autoware_trajectory_follower_node/README.md#on-the-safety-island).

### Changes from upstream

| Change                                                                                                                                          | Why                                                                                                                   |
| :---------------------------------------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------- |
| `package.xml`: no `autoware_utils_diagnostics`, `autoware_utils_pcl`, `autoware_utils_tf`, `autoware_utils_uuid`; their headers here are unused | RTOS: the island has no point clouds and no tf2 listener, and the follower includes none of them; they are not ported |
