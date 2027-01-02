# Reusing autoware-safety-island for I9-I12

|        |                                                                                                                    |
| :----- | :----------------------------------------------------------------------------------------------------------------- |
| Status | **Decided** by the implementation team; answers open point P4 of [ARCHITECTURE.md](../ARCHITECTURE.md)             |
| Source | `autoware-safety-island` (Apache-2.0), branch `nano-ros` of the NEWSLabNTU fork                                    |
| Target | `I9`-`I12` in [PLAN-S32Z2.md](../PLAN-S32Z2.md): trajectory follower, MPC lateral, PID longitudinal, follower base |

## 1. Decision

The repository does not start from `autoware-safety-island`, and it does not
import that repository's controller port. `I9`-`I12` are ported from
Autoware's own sources, like every other `I*` node
([implementation-conventions.md](implementation-conventions.md)):

1. The packages come from the Autoware release the island runs against
   (Autoware 2.1.0: autoware_universe 0.53.2, autoware_core 1.10.0,
   autoware_utils 1.11.0), under their Autoware names in `src/`, with the
   Autoware libraries they link. They stay C++, on nano-ros's
   rclcpp-compatible API.
2. The port stays near upstream. A change forced by the RTOS (no exceptions,
   no file system, a narrowed `package.xml`, a static configuration) is
   accepted and listed in the package README's "Changes from upstream" table.
   A change forced by a gap in nano-ros's ROS API is not made here: the gap is
   reported to nano-ros, and the port waits for the fix.
3. `I10` gains the solver bounds `PLAN-S32Z2.md` asks for (OSQP iteration
   cap, time budget) on Autoware's OSQP solver.

`autoware-safety-island` is a reference only: what its port needed from the
platform shows where to look, and its runs on the emulated Cortex-R52 give
numbers to compare against.

## 2. Why not import the existing port

| Area          | autoware-safety-island (`nano-ros`)                                        | This repository                                |
| :------------ | :------------------------------------------------------------------------- | :--------------------------------------------- |
| Autoware base | 2025.02 (Universe 0.40.0)                                                  | 2.1.0 (Universe 0.53.2)                        |
| Node          | rewritten (`controller_pkg::Controller`), own logger, clock and CAN output | Autoware's `controller_node.cpp`               |
| Libraries     | trimmed copies of the utilities; Eigen in place of tf2                     | Autoware's packages, as released               |
| MPC solver    | `unconstraint_fast` only, no OSQP                                          | OSQP, Autoware's default, with the `I10` bound |
| Function      | Autoware's trajectory follower on the island                               | `I9`-`I12`, partition P3 (QM), bounded by `I1` |
| Middleware    | Cyclone DDS                                                                | zenoh                                          |

Its changes are the kind the port policy refuses: a rewritten node and
replaced libraries are not upstream code, and OSQP, the solver the `I10`
bound applies to, is not in it.

## 3. What is reused

| From `autoware-safety-island`                                    | Use here                                                                   |
| :--------------------------------------------------------------- | :------------------------------------------------------------------------- |
| The Eigen 3.4 change for `arm-none-eabi` (`eigen-psincos-int32`) | The same fix, `third_party/eigen/patches/`, applied at configure           |
| Its measurements on QEMU MPS3-AN536 (control rate, heap peak)    | A comparison for `I9`-`I12` on `qemu_r52`; not a timing claim              |
| `asi_common`, the S32Z270 board package and its devicetree       | Read for what the controllers need from the platform; `platforms/` owns it |

Not taken: its sources, its message packages, its Zephyr apps, its demo and
its build scripts.

## 4. Order

1. Import the Autoware packages unchanged, at the release versions above.
2. Bring the general-purpose libraries they include as git submodules
   (`third_party/`).
3. Port: only RTOS changes, each listed. Report each nano-ros gap the build
   meets, and leave the build failing on it until nano-ros fixes it.
4. Add the OSQP iteration cap and the `I10` time budget; state the budget in
   the contract.
5. Wire the follower into the images (partition P3) and close the loop on
   `qemu_r52` against Autoware.

Each step is a commit; the import commit names the Autoware repositories,
versions and commits, and keeps the upstream licence and copyright headers.

## 5. Open items

- `I10` on the X5H runs on the A720AE (QM) behind a cross-cluster transport;
  nothing in this port provides that path yet.
