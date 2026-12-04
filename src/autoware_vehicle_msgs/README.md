# autoware_vehicle_msgs

## Purpose

The part of Autoware's `autoware_vehicle_msgs` that the island's ported nodes use, copied
unchanged from Autoware's `autoware_msgs` repository, release `1.13.0`, the version Autoware 2.1.0 pins in
`repositories/autoware.repos`.

The island talks to Autoware on the HPC and runs Autoware's own nodes, so
these types must be Autoware's, field for field; they are copied, never
redefined. The ROS 2 base image does not carry them, and nano-ros generates
the island's types from the `.msg` and `.srv` files in the workspace.

## Interfaces

| Interface                   | Used by                   |
| :-------------------------- | :------------------------ |
| `msg/ControlModeReport`     | `I7` mrm_handler (input)  |
| `msg/GearCommand`           | `I7` mrm_handler          |
| `msg/HazardLightsCommand`   | `I7` mrm_handler (output) |
| `msg/TurnIndicatorsCommand` | `I7` mrm_handler (output) |

## Updating

Copy the files of the version Autoware pins and change nothing in them. A
type the island needs and Autoware does not have belongs in
`autoware_safety_island_msgs`.
