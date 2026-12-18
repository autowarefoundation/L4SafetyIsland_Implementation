# autoware_si_synthetic_load

## Purpose

The synthetic load of each partition of design V1.0 section 9.1 that has no
node yet ([WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section
2.1), so the partition map runs before the safety nodes exist. It also holds
the priority-order test of issue #21: a P3 hog and the stand-in for an `I10`
MPC overrun must never preempt P0-P2 (design V1.0 section 9.3 risk 3).

## Inner-workings / Algorithms

One node, one timer per load, each timer in a callback group named after its
load. The bringup's `system.toml` binds each group to its partition's sched
task, so the load runs at the partition's priority. A load runs only when the
launch file sets its `<load>_busy_us`.

| Load  | Partition | Period  |
| :---- | :-------- | :------ |
| `p0`  | P0        | 10 ms   |
| `p1`  | P1        | 20 ms   |
| `p2`  | P2        | 50 ms   |
| `p3`  | P3        | 25 ms   |
| `p3s` | P3s       | 100 ms  |
| `p4`  | P4        | 1000 ms |
| `i10` | P3        | 25 ms   |

Each activation is busy for `<load>_busy_us`, and every
`<load>_overrun_every`-th one for `<load>_overrun_us` instead
(`si_nodes::synthetic_load::SyntheticLoad`).

Each load records its start and end in a trace. With `check_after_ms` set, a
`check` callback freezes the trace after that time and checks it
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

| Name                   | Type    | Description                                                     |
| :--------------------- | :------ | :-------------------------------------------------------------- |
| `<load>_busy_us`       | integer | Busy time of each activation; the load runs only when it is set |
| `<load>_overrun_every` | integer | Every this many activations overrun; 0 never (default)          |
| `<load>_overrun_us`    | integer | Busy time of an overrunning activation                          |
| `check_after_ms`       | integer | When set, check the trace this long after start                 |

The bringup sets them in `launch/nodes/si_synthetic_load.launch.xml` (the
images) and `launch/test/partitions.launch.xml` (the test).
