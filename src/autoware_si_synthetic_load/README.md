# autoware_si_synthetic_load

## Purpose

The synthetic load of each partition of design V1.0 section 9.1 that has no
node yet ([WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section
2.1), so the partition map runs before the safety nodes exist. It also holds
the priority-order test of issue #21: a P3 hog and the stand-in for an `I10`
MPC overrun must never preempt P0-P2 (design V1.0 section 9.3 risk 3).

## Inner-workings / Algorithms

One node per load, all of one class, `SyntheticLoadNode`. Each node's `load`
parameter names its load; the node creates that load's timer in its one
callback group, `load`, and the bringup's `system.toml` binds the group to the
load's partition. One node binds one partition: nano-ros runs a node whose
callback groups span several sched tasks on one executor, so a load in its
own node is what makes it a task of its partition.

| Node                | `load`  | Partition | Period  |
| :------------------ | :------ | :-------- | :------ |
| `si_load_p0`        | `p0`    | P0        | 10 ms   |
| `si_load_p1`        | `p1`    | P1        | 20 ms   |
| `si_load_p2`        | `p2`    | P2        | 50 ms   |
| `si_load_p3`        | `p3`    | P3        | 25 ms   |
| `si_load_p3s`       | `p3s`   | P3s       | 100 ms  |
| `si_load_p4`        | `p4`    | P4        | 1000 ms |
| `si_load_i10`       | `i10`   | P3        | 25 ms   |
| `si_priority_check` | `check` | P0        | 100 ms  |

Each activation is busy for `<load>_busy_us`, and every
`<load>_overrun_every`-th one for `<load>_overrun_us` instead
(`si_nodes::synthetic_load::SyntheticLoad`).

Each load records its start and end in a trace shared by the nodes. The
`check` node freezes the trace `check_after_ms` after start and checks it
(`si_nodes::synthetic_load::check_priority_order`): on one core, a callback
that starts while a less urgent band's callback is open preempted it, and any
other overlap is an inversion. It prints, per load, the activations, the
preemptions and the period between starts (recorded, not judged), then
`priority order: PASS` when there is no inversion, P0-P2 all ran and P3 was
preempted at least once, otherwise `priority order: FAIL`.

## Inputs / Outputs

None: the loads publish nothing.

## Parameters

Declared in [schema/si_synthetic_load.schema.json](schema/si_synthetic_load.schema.json);
the default, [config/si_synthetic_load.param.yaml](config/si_synthetic_load.param.yaml),
runs no load.

| Name                   | Type    | Description                                             |
| :--------------------- | :------ | :------------------------------------------------------ |
| `load`                 | string  | The load this node runs, or `check`                     |
| `<load>_busy_us`       | integer | Busy time of each activation                            |
| `<load>_overrun_every` | integer | Every this many activations overrun; 0 never (default)  |
| `<load>_overrun_us`    | integer | Busy time of an overrunning activation                  |
| `check_after_ms`       | integer | The `check` node checks the trace this long after start |

The bringup sets them in `launch/nodes/si_synthetic_load.launch.xml` (the
images) and `launch/test/partitions.launch.xml` (the test).
