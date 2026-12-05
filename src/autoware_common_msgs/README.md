# autoware_common_msgs

## Purpose

The part of Autoware's `autoware_common_msgs` that the island's ported nodes use, copied
from Autoware's `autoware_msgs` repository, release `1.13.0`, the version Autoware 2.1.0 pins in
`repositories/autoware.repos`.

The island talks to Autoware on the HPC and runs Autoware's own nodes, so
these types must be Autoware's, field for field; they are copied, never
redefined. The ROS 2 base image does not carry them, and nano-ros generates
the island's types from the `.msg` and `.srv` files in the workspace.

## Interfaces

| Interface            | Used by                                       |
| :------------------- | :-------------------------------------------- |
| `msg/ResponseStatus` | `tier4_system_msgs/srv/OperateMrm` (response) |

## Change from Autoware

One field carries a bound the island's message rule needs
(`scripts/check_msg_bounds.py`, `autoware_safety_island_msgs/README.md`):

| Field                    | Autoware | Here          | Why                                                                   |
| :----------------------- | :------- | :------------ | :-------------------------------------------------------------------- |
| `ResponseStatus.message` | `string` | `string<=128` | The island sizes its pools from the bounds; no island server fills it |

The CDR encoding of a bounded string is the unbounded one's, so a Humble
peer reads the same bytes. On Jazzy the type hash includes the bound, so a
service carrying it does not match Autoware's across the HPC link; no such
service crosses it today.

## Updating

Copy the files of the version Autoware pins and change nothing in them
but the bound above. A
type the island needs and Autoware does not have belongs in
`autoware_safety_island_msgs`.
