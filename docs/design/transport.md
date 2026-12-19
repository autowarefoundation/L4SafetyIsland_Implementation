# Transport: the HPC boundary and the intra-island transport

|                 |                                                                                                                                  |
| :-------------- | :------------------------------------------------------------------------------------------------------------------------------- |
| Status          | HPC boundary **decided** (Autoware's RMW); intra-island transport **provisional** (open decision 7, plan Q3)                     |
| Design baseline | Release V1.0, section 9.3 ("The allocation-policy decision")                                                                     |
| Plan            | [PLAN-S32Z2.md](../PLAN-S32Z2.md) Q3 and section 4.3; [WP0-WP3-SafetyFloor.md](../WP0-WP3-SafetyFloor.md) section 2.2; issue #22 |
| nano-ros        | nightly-2026-12-17 (`nros-toolchain.toml`)                                                                                       |

The configuration is in `src/autoware_safety_island_bringup/system.toml`
(`[system]` and `[image.*]`); this page records why, and the allocation
baseline.

## 1. HPC boundary: Autoware's own RMW

Operator decision, 2026-12-18: the island and Autoware talk ROS 2 directly,
with no bridge, on the RMW unmodified Autoware runs: Cyclone DDS
(`rmw_cyclonedds_cpp`) or zenoh (`rmw_zenoh_cpp`). The RMW is a `system.toml`
choice, never a code switch (decision C3 in
[implementation-conventions.md](implementation-conventions.md)). The plan's
WP1 deliverable says the same (WP0-WP3-SafetyFloor.md section 2.2, #155);
design section 9.3 recommends Cyclone DDS on the `N1`/`H1` boundary.

### 1.1 How the RMW is chosen

| Setting                        | Where                                                          | What it decides                                                                                                                             |
| :----------------------------- | :------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------ |
| `[system] rmw`                 | `system.toml`                                                  | every image's RMW, `zenoh` today                                                                                                            |
| `[image.<id>] rmw`             | `system.toml`                                                  | one image's RMW; nano-ros builds one image per RMW, so an image on Cyclone DDS is `<id>_cyclonedds` beside `<id>`                           |
| `[system] domain_id`           | `system.toml`                                                  | the ROS domain, 0 (the ego's); `ROS_DOMAIN_ID` overrides it when a Linux image runs; an image may state its own `domain_id`                 |
| `locator`, `NROS_LOCATOR`      | `[image.<id>]`, the environment                                | zenoh: the router an image is a client of                                                                                                   |
| `rmw_config`, `CYCLONEDDS_URI` | `[image.<id>]` (default `rmw/cyclonedds.xml`), the environment | Cyclone DDS: its own XML, baked into a board image; on Linux the variable composes with it                                                  |
| `features = ["safety"]`        | `[image.<id>]`                                                 | SI-E2E on zenoh images only (below)                                                                                                         |
| `L4SI_RMW`                     | the integration lane (`ci/scripts/lib.sh`)                     | `zenoh` or `cyclonedds` for the ego and the island alike: the ego pilot's `rmw:`, the router, and the island image (`<id>` or `<id>_<rmw>`) |

The wire is the stock RMW's: on zenoh the key expressions start with the
domain id and carry the type name and hash as `rmw_zenoh_cpp` writes them, and
the island is a client of the HPC's `rmw_zenohd`; on Cyclone DDS nano-ros
links Cyclone DDS 0.10.5, the version ROS 2 Humble's `rmw_cyclonedds_cpp` runs
on. The Cyclone DDS wire is not exercised here yet (gap 1).

E2E: only nano-ros's zenoh backend carries SI-E2E (e2e-configuration.md G4).
Each zenoh image declares `features = ["safety"]`; a `[system]` feature would
reach every image, and nano-ros refuses `safety` on Cyclone DDS ("capability
'safety' is declared, but the 'cyclonedds' RMW does not carry it").
`scripts/check_e2e.py` fails a zenoh image without `safety` and any other
image with it, and lists each image that runs without E2E.

### 1.2 Where each image stands

| Image                                     | zenoh                                                                                     | Cyclone DDS                |
| :---------------------------------------- | :---------------------------------------------------------------------------------------- | :------------------------- |
| `host`, `host_maximum_safety`, host tests | `NROS_LOCATOR`: the router `nros run` starts, or the ego's router in the integration lane | not declared: gap 1        |
| `host_freertos`                           | the board's default: the router `nros run` starts                                         | not declared: gap 1        |
| `qemu_r52`                                | `locator = "tcp/10.0.2.2:7447"`: the job's `rmw_zenohd`, through QEMU's user network      | not declared: gaps 1 and 2 |
| `s32z2`                                   | the board's Ethernet to the HPC: #20 (plan Q10)                                           | not declared: gap 1        |

On zenoh, the `host` image against Autoware 2.1.0's image (`rmw_zenoh_cpp`
0.1.11, Humble), 2026-12-18: `ros2 node list` lists the island's seven nodes,
`ros2 topic info -v /api/operation_mode/state` its `mrm_handler`
subscription, `ros2 topic echo` receives its `/system/fail_safe/mrm_state`,
and an `OperationModeState` the HPC publishes reaches `mrm_handler`. In the
integration lane (`L4SI_RMW=zenoh`, `host` target) the ego's graph lists the
island's nodes among 150 and its `mrm_handler` among the 11 subscribers of
`/api/operation_mode/state`. With `L4SI_RMW=cyclonedds` the ego runs on
`rmw_cyclonedds_cpp` and the smoke suite passes; the island is refused there
until an image builds on Cyclone DDS.

nano-ros gaps; nothing here works around them:

1. **Cyclone DDS type support for nested interface packages.** nano-ros
   generates Cyclone's type support from each `.msg` with the parent of its
   `msg/` directory as the package root. `autoware_adapi_v1_msgs` keeps its
   messages in `<package>/<group>/msg/`, so the generator looks for
   `autoware_adapi_v1_msgs/common/package.xml` and stops; every image here
   uses that package (`/api/operation_mode/state`). Seen building `host` and
   `qemu_r52` on Cyclone DDS with the pinned release.
2. **No forwarded ports for a QEMU guest on Cyclone DDS.** QEMU's user network
   carries no multicast, so a guest on Cyclone DDS needs unicast peers (a baked
   `rmw/cyclonedds.xml`) and the guest's two unicast ports forwarded to the
   host. `nros run` starts QEMU with `-nic user,model=lan9118` and has no
   setting for `hostfwd`.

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
