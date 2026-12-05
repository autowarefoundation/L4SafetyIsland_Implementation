# autoware_adapi_v1_msgs

## Purpose

The part of Autoware's `autoware_adapi_v1_msgs` that the island's ported nodes use, copied
unchanged from Autoware's `autoware_adapi_msgs` repository, release `1.9.2`, the version Autoware 2.1.0 pins in
`repositories/autoware.repos`.

The island talks to Autoware on the HPC and runs Autoware's own nodes, so
these types must be Autoware's, field for field; they are copied, never
redefined. The ROS 2 base image does not carry them, and nano-ros generates
the island's types from the `.msg` and `.srv` files in the workspace.

## Interfaces

| Interface                | Used by                                                  |
| :----------------------- | :------------------------------------------------------- |
| `msg/MrmState`           | `I7` mrm_handler (output, `/system/fail_safe/mrm_state`) |
| `msg/OperationModeState` | `I7` mrm_handler (input)                                 |

## Updating

Copy the files of the version Autoware pins and change nothing in them. A
type the island needs and Autoware does not have belongs in
`autoware_safety_island_msgs`.
