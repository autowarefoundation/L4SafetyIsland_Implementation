# Patches

Patches the image applies to upstream sources it builds (`ci/runner/Dockerfile`,
`fixes-build` stage).

| Patch                                           | Upstream                                                                       | Applies to                                        |
| ----------------------------------------------- | ------------------------------------------------------------------------------ | ------------------------------------------------- |
| `rclcpp-2445-hold-notify-guard-condition.patch` | [ros2/rclcpp#2445](https://github.com/ros2/rclcpp/issues/2445), open on Humble | rclcpp at the image's installed release (16.0.21) |

`rclcpp-2445-hold-notify-guard-condition.patch`: a Humble executor keeps each callback
group's notify guard condition in its wait set by raw pointer. A group destroyed while
another executor thread waits on that wait set leaves `rcl_wait` with a freed guard
condition; on `rmw_zenoh_cpp`, behavior_path_planner's module reset after a re-route
aborted its component container this way. The patch keeps a strong reference per
executor until the executor removes the guard condition from its memory strategy. The
references live in a table outside `rclcpp::Executor`, so the class layout and the ABI do
not change; only the ego pilot loads the patched `librclcpp.so` (its overlay comes first
on `LD_LIBRARY_PATH`).
