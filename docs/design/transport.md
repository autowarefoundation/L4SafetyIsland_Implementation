# Transport: the HPC boundary and the intra-island transport

|                 |                                                                                                                                  |
| :-------------- | :------------------------------------------------------------------------------------------------------------------------------- |
| Status          | HPC boundary **decided** (zenoh); intra-island transport **provisional** (open decision 7, plan Q3)                              |
| Design baseline | Release V1.0, section 9.3 ("The allocation-policy decision")                                                                     |
| Plan            | [PLAN-S32Z2.md](../PLAN-S32Z2.md) Q3 and section 4.3; [WP0-WP3-SafetyFloor.md](../WP0-WP3-SafetyFloor.md) section 2.2; issue #22 |
| nano-ros        | nightly-2026-12-17 (`nros-toolchain.toml`)                                                                                       |

The configuration is in `src/autoware_safety_island_bringup/system.toml`
(`[system]` and `[image.*]`); this page records why, and the allocation
baseline.

## 1. HPC boundary: zenoh

Q3 (operator, 2026-12-18): the HPC boundary in WP1 is zenoh, as the
integration lane runs Autoware on `rmw_zenoh_cpp`. Design section 9.3
recommends Cyclone DDS on the `N1`/`H1` boundary and the plan's WP1
deliverable says the same; neither is changed here. A Cyclone DDS boundary is
not part of #22: `[system] rmw` remains the one switch (decision C3 in
[implementation-conventions.md](implementation-conventions.md)).

| Image                                     | Where it connects                                                                         |
| :---------------------------------------- | :---------------------------------------------------------------------------------------- |
| `qemu_r52`                                | `locator = "tcp/10.0.2.2:7447"`: the job's `rmw_zenohd`, through QEMU's user network      |
| `host`, `host_maximum_safety`, host tests | `NROS_LOCATOR`: the router `nros run` starts, or the ego's router in the integration lane |
| `host_freertos`                           | the board's default: the router `nros run` starts                                         |
| `s32z2`                                   | the board's Ethernet to the HPC: #20 (plan Q10)                                           |

Every image is a zenoh-pico client of the router, in `[system] domain_id`
(0, the ego's). The island adds no bridge and no type adaptation: Autoware's
graph lists the island's nodes and topics as it lists its own.

## 2. Intra-island transport: provisional

Open decision 7 is final before WP3 measures timing. Until then the nodes of
one image share one zenoh-pico session and reach each other inside it, never
through the router:

- topics: zenoh-pico's local subscriber path, always on;
- services (`I7` to `I6`, `OperateMrm`): zenoh-pico's local queryable path,
  stated per deployment image as `[image.<id>.knobs.rmw] local_queryable = 1`
  (nano-ros derives the same value from the entity inventory; it is stated so
  the choice is recorded where it is made).

It is configuration: changing it touches no node source. Partitions on other
cores (design section 9.1) are one image today; a cross-core transport is part
of the final decision.

## 3. Allocation baseline

nano-ros's `rmw-alloc-sites.py` (design section 9.3, plan section 4.3), from
the pinned release's sources, 2026-12-18:

| Backend    | Steady state (per message) | Create / init |
| :--------- | -------------------------: | ------------: |
| zenoh      |                          0 |             4 |
| cyclonedds |                          1 |             8 |
| xrce       |                          0 |            12 |

The zenoh sites are `z_malloc` calls in `zpico.c`, all at declaration:
`zpico_subscriber_history_query`, `zpico_declare_liveliness`,
`zpico_queryable_declare_adv_token`. `--check` passes: every steady-state site
is declared. The report counts nano-ros's own sites only; zenoh-pico's
allocations below `z_malloc` are not measured, so a zenoh image still calls
the allocator per message inside zenoh-pico.

The script reads the backends' sources, not an image: the same report holds
for `qemu_r52` and `s32z2`. It lists files with `git ls-files`, so from an
installed SDK (no git checkout) it prints zero sites and exits 0. The
baseline above was taken from a git snapshot of the SDK's `packages/rmw` and
`scripts`.

To repeat it:

```bash
sdk="$NROS_HOME/sdk/nros/$(sed -n 's/^version = "\(.*\)"/\1/p' nros-toolchain.toml)/share/nano-ros"
w="$(mktemp -d)" && mkdir "$w/packages" && cp -r "$sdk/scripts" "$w" && cp -r "$sdk/packages/rmw" "$w/packages"
git -C "$w" init -q && git -C "$w" add packages/rmw && git -C "$w" -c user.name=x -c user.email=x@x commit -qm sdk
python3 "$w/scripts/rmw-alloc-sites.py" && python3 "$w/scripts/rmw-alloc-sites.py" --check
```
