# external

Autoware's message repositories, as git submodules. The island's ported
nodes talk to Autoware's nodes on the HPC, so they use Autoware's own types,
never copies. nano-ros generates them from these sources;
`nros.toml` lists each repository under `[workspace] package_paths`, which
puts it on `NROS_INTERFACE_SEARCH_PATH` ahead of the ROS 2 install.

| Submodule                | Packages the island uses                                                                        | Version       |
| :----------------------- | :---------------------------------------------------------------------------------------------- | :------------ |
| `autoware_msgs`          | `autoware_common_msgs`, `autoware_control_msgs`, `autoware_vehicle_msgs` and their dependencies | `1.13.0`      |
| `autoware_adapi_msgs`    | `autoware_adapi_v1_msgs`                                                                        | `1.9.2`       |
| `autoware_internal_msgs` | `autoware_internal_debug_msgs`, `autoware_internal_msgs`, `autoware_internal_planning_msgs`     | `1.16.0`      |
| `tier4_autoware_msgs`    | `tier4_system_msgs`                                                                             | `1.0.0-alpha` |

Each version is the one Autoware 2.1.0 pins in `repositories/autoware.repos`,
the release the island runs against on the HPC.

## Rules

- Never edit a file in a submodule. A string or sequence the island needs
  bounded gets its bound in the workspace's `nros-codegen.toml`.
- Every Autoware message package a node reaches, directly or through another
  package, must come from here. One that is missing resolves from the ROS 2
  install instead, if it has one, and may be another version.
- The standard ROS 2 packages (`std_msgs`, `builtin_interfaces`,
  `geographic_msgs`, ...) come from the ROS 2 install
  ([getting-started.md](../docs/getting-started.md)).

## Moving to a new Autoware release

Move all submodules together, to the versions the new release pins in its
`repositories/autoware.repos`, in one pull request:

```bash
git -C external/autoware_msgs fetch --tags
git -C external/autoware_msgs checkout <version>
git add external/autoware_msgs
```

Update the table above, then build every image (`nros build --all`) and run
the host tests; a type change shows there.
