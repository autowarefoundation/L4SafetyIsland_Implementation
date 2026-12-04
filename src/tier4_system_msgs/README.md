# tier4_system_msgs

## Purpose

The part of Autoware's `tier4_system_msgs` that the island's ported nodes use, copied
unchanged from the `tier4_autoware_msgs` repository, release `1.0.0-alpha`, the version Autoware 2.1.0 pins in
`repositories/autoware.repos`.

The island talks to Autoware on the HPC and runs Autoware's own nodes, so
these types must be Autoware's, field for field; they are copied, never
redefined. The ROS 2 base image does not carry them, and nano-ros generates
the island's types from the `.msg` and `.srv` files in the workspace.

## Interfaces

| Interface                       | Used by                     |
| :------------------------------ | :-------------------------- |
| `msg/OperationModeAvailability` | `N2` -> `I7` (D1)           |
| `msg/MrmBehaviorStatus`         | MRM operators -> `I7` (D12) |
| `msg/EmergencyHoldingState`     | `I7` mrm_handler (output)   |
| `srv/OperateMrm`                | `I7` -> MRM operators (D12) |

## Updating

Copy the files of the version Autoware pins and change nothing in them. A
type the island needs and Autoware does not have belongs in
`autoware_safety_island_msgs`.
