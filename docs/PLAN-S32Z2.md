# Implementation and Demo Plan — Safety Island on NXP S32Z2

| | |
| :-- | :-- |
| Design baseline | *L4 Safety Island for Autoware — Software Design*, **Release V1.0** (version 20261023) |
| Platform | **NXP S32Z280** on the **S32Z280-400EVB** evaluation board (400 MAPBGA), **FreeRTOS + nano-ros**: the Least-Cost branch of design D10 / §9.5. Platform choice: [PLATFORM-CHOICE.md](PLATFORM-CHOICE.md) |
| Status | Plan, for review. No code is written against it yet. |
| Companion | [ARCHITECTURE.md](ARCHITECTURE.md) — how S32Z2 and R-Car X5H share one code base |

Node identifiers (`I*` migrated Autoware nodes, `N*` new island nodes, `H*` new HPC nodes, `B1`–`B6`
behaviours) are those of the design. Section references (§) point into the design document.

---

## 1. What is being built

### 1.1 The S32Z2 island

| Item | Least-Cost branch on S32Z2 (§9.5) |
| :-- | :-- |
| Processor | S32Z280: 8 × Cortex-R52 at up to 1 GHz (lockstep or split), Neon, DSP/ML processor, 19 MB on-chip SRAM, TSN Ethernet switch, CAN FD |
| Board | **S32Z280-400EVB** (400 MAPBGA): 2 × 1 Gbps Ethernet, 2 × CAN FD, 2 × CAN XL, LIN, SPI, HyperFlash + serial flash, SDHC, JTAG and Aurora trace; S32X-MB I/O extension. No LPDDR4, which the island does not need (§9.5 keeps every buffer on chip). User guide UG10272 |
| Forward camera (rank 1) | 1 × low-resolution mono, 100BASE-T1 Ethernet; encodes its own B5 video stream |
| Radar (rank 2) | **none**, so **`N6` is not built for this platform** |
| Ultrasonic (rank 3) | 5: three across the front, two on the kerb side |
| IMU / GNSS (rank 4) | 1 |
| Lidar (rank 5) | 1 × **solid-state 3D LiDAR** (in the lab), in place of the design's 2D lidar (§1.3); **`N13` is built**, and it is `I19`'s AEB input |
| Island ODD | City-road class, about 30 km/h fallback speed, fair weather |
| First vehicle | NTU golf cart (steering angle + velocity interface; `I15` not needed) |

### 1.2 Node inventory for this platform

**Migrated Autoware nodes (§4.1)**: 17 built, 1 not needed on the golf cart.

| # | Package | Tier | Partition | Status | Work package |
| :-- | :-- | :-- | :-- | :-- | :-- |
| I1 | `control_command_gate` | T0 | P0 | port | WP3 |
| I2 | `command_mode_decider` | T0 | P0 | port; **plugins replaced by a static table** | WP3 |
| I3 | `command_mode_switcher` | T0 | P0 | port; static configuration | WP3 |
| I4 | `command_mode_types` | — | lib | port (header-only) | WP0 |
| I5 | `stop_mode_operator` | T0 | P0 | port; already ported in the evaluation island | WP2 |
| I6 | `mrm_emergency_stop_operator` | T0 | P0 | port; already ported in the evaluation island | WP3 |
| I7 | `mrm_handler` | T0 | P0 | port; already ported. Availability re-sourced from `N2`; timeout re-parameterised (500 ms breaks the 70 ms budget) | WP3 |
| I8 | `control_validator` | T1 | P1 | port | WP7 |
| I9–I12 | `trajectory_follower_node`, MPC lateral, PID longitudinal, follower base | T2 | P3 | **already ported (phase 0)**; retarget to S32Z2; OSQP iteration cap + time budget on I10 | WP1 |
| I13 | `pure_pursuit` | T1 | P1 | port | WP4 |
| I14 | `shift_decider` | T2 | P3 | port (optional: `I5` auto-park covers gear P) | WP4 |
| I15 | `raw_vehicle_cmd_converter` | T2 | P3 | **not built for the golf cart**; per vehicle | — |
| I16 | vehicle interface | T0 | P0 | **new per vehicle** (golf-cart CAN FD); E2E-protected | WP2 |
| I19 | `autonomous_emergency_braking` | T1s | P2 | port; input = `N13` lidar `PointCloud2` | WP5 |
| I20 | `collision_detector` | T1s | P2 | port; input = `N13` + `N15` | WP5 |

**New island nodes (§6)**: 21 built (18 safety nodes plus `N21`–`N23` for B5/B6), `N6` not built, `N20` optional.

| # | Node | Tier | Partition | Work package |
| :-- | :-- | :-- | :-- | :-- |
| N1 | `si_safety_gateway`: E2E ingress / egress | T0 | P0 | WP2 |
| N2 | `si_hpc_supervisor`: liveness, `OperationModeAvailability`, recovery verdict | T0 | P0 | WP2 (+ compliance supervision in WP7, recovery verdict in WP9) |
| N3 | `si_state_machine` | T0 | P0 | WP3 (states grow WP6–WP9) |
| N4 | `si_vehicle_state_estimator` | T0 | P0 | WP2 |
| N5 | `si_corridor_monitor` | T1 | P1 | WP7 |
| N7 | `si_mrm_planner` (also called `si_mrm_profile`) | T1 | P1 | WP4 (ramp) → WP6 (pull-over path) → WP9 (`v_hold`) |
| N8 | `si_fault_manager` | T0 | P0 | WP3 (sources added in every later WP) |
| N9 | `si_actuator_supervisor` | T1 | P1 | WP2 |
| N10 | `si_envelope_monitor` | T1 | P1 | WP7 |
| N11 | `si_event_recorder` | T3 | P4 | WP10 |
| N12 | `si_time_quality_monitor` | T1 | P1 | WP2 |
| N13 | `si_scan_guard`: 3D LiDAR (design: 2D lidar; §1.3) | T1s | P2 | WP5 |
| N14 | `si_vision_guard`: camera; **the mandatory sensing node** | T1s | P2 | WP5 |
| N15 | `si_proximity_guard`: ultrasonic | T1s | P2 | WP5 |
| N16 | `si_safety_world_model` | T1s | P2 | WP5 |
| N17 | `si_sensor_health`: declares the blackout | T1s | P2 | WP3 (camera validity only) → WP5 (full) |
| N18 | `si_pull_over_manager` | T1 | P1 | WP6 |
| N19 | `si_odd_monitor` | T1s | P2 | WP7 |
| N20 | `si_object_digest` *(optional, §3.5)* | T1s | P2 | WP10 |
| N21 | `si_rcc_link` *(RCC comms deferred in V1.0)* | T1/T3 | P1/P4 | WP8 (interface + stub) |
| N22 | `si_teleop_streamer`: forwards the camera's own stream | T3 | P3s | WP8 (stub) |
| N23 | `si_local_control`: wired joystick | T1 | P1 | WP8 |

**HPC-side nodes (§7)** are built on the Autoware side in parallel. They are dependencies of the
island WPs, listed in §3.3.

### 1.3 Lab deviation: a solid-state 3D LiDAR in place of the 2D lidar

The V1.0 design gives the Least-Cost branch a single-plane **2D lidar** (rank 5, optional). The lab
has a **solid-state 3D LiDAR** available now, so the S32Z2 island uses it in that slot. This is a
deviation of the implementation from the design, recorded here; the released design is unchanged.

**What does not change.** The lidar keeps its rank-5 role exactly (§6.2, §9.4 rung E): it is
optional, it may **confirm or disqualify** (a refuge, a corridor, free space) and add hazards, and it
may **never qualify a refuge, supply a corridor, or lift a blackout**. It "adds confidence, never
capability". Therefore the island ODD claim stays as §9.5 states it: city-road class, about 30 km/h,
fair weather. A 3D lidar loses range in fog and spray together with the camera, as the 2D one does.

**What changes, node by node.**

| Node | With the 2D lidar (design) | With the 3D LiDAR (this plan) |
| :-- | :-- | :-- |
| `N13` scan guard | ~1080 points per scan, planar occupancy | Crop to the ego corridor and near field, ground segmentation, voxel downsample to a **fixed-capacity** `PointCloud2`; free-space distance ahead, nearest in-path return, kerb height and position |
| `I19` AEB | Planar returns: a low or overhanging obstacle can be missed | Height-resolved returns: fewer ground false positives, catches low and overhanging obstacles |
| `I20` collision detector | Planar near field | 3D near field, limited by the LiDAR's minimum range and field of view; the ultrasonics still guard the last metre |
| `N16` world model | Confirming channel | Same role, richer confirmation |
| `N18` pull-over | Confirms the physical edge | Confirms the edge **and measures kerb height**, which can disqualify an unsafe refuge |
| `N19` ODD monitor | Lidar-vs-camera divergence; return range and intensity | Same test with more returns per frame; multi-echo if the sensor provides it |
| `N22` B5 stream | Planar scan | Downsampled cloud only, within the stream's bit-rate bound |

**What it costs on the S32Z2.** A 2D scanner delivers about 43 k points/s (1080 × 40 Hz). Solid-state
3D LiDARs typically deliver 10^5 to several 10^5 points/s, at tens of Mbit/s over Ethernet. That
moves `N13` from about 5 Mop/s (§9.5) to the largest P2 load after `N14`, and its frame buffer to
roughly a megabyte or more of the 19 MB SRAM. `N13` must reduce each frame to its fixed output
bound inside its P2 period, and Q9 below has to be answered before WP5 sizes it.

**What it could enable later (not taken here).** A 3D LiDAR's forward range would cover the 43 m
stopping distance at 60 km/h that §9.5 says a low-cost 2D lidar cannot. Using that to raise the
Least-Cost `v_odd` would make the lidar a capability, which contradicts its rank-5 role; it is a
**design change for the WG**, not something this plan assumes.

---

## 2. Dependencies among the nodes

### 2.1 Source and method

Every edge comes from the edge catalogue in `messageflow/L4SafetyIsland-MessageFlow.md` (§3, tables
A–F, and the E / V badges), restricted to this platform: `N6` removed, `N13` kept, `I15` dropped. An
edge *u → v* means **v consumes a message u produces**. Taken literally, 24 of the island's nodes form a
single cycle. The vehicle closes the loop (`I1 → I16 → N4 → I9 → I1`), and every behaviour
reports its status back to the node that commanded it. To get a build order, the plan separates two
kinds of edge:

- **Forward edges**: a node needs this input to do its job. They set the order.
- **Feedback edges**: the actuator command path (`I1 → I16`, `I1 → N9`) and the status and
  acknowledgement replies (`N7 → N3`, `N5 → N3`, `N18 → N3`, `N18 → I7`, `I6 → I7`, `N10 → N2`,
  `N18 → N19`, `N3 → N5`, `N3 → N21`). Node tests stub them, and only integration closes them.

### 2.2 Dependency levels

A node at level *k* needs only nodes at levels below *k* (forward edges only):

| Level | Nodes | Depends on |
| :-- | :-- | :-- |
| **L0** | `I16` · `N12` · `N13` · `N14` · `N15` · `N17` · `N23` | hardware and the HPC only |
| **L1** | `I5` · `N1` · `N9` · `N16` | `I16`; `N12`; the sensing ingest |
| **L2** | `N2` · `N4` | `N1`, `I16` |
| **L3** | `I9` (+ I10–I12) · `I19` · `I20` · `N5` · `N19` · `N21` · `N22` | `N4`, `N1`, sensing |
| **L4** | `I8` · `I14` · `N10` | `I9`, `N4`, `N16`, `N19` |
| **L5** | `N8` | **11 producers**: `I8 I19 I20 N1 N2 N5 N9 N16 N17 N21 N23` |
| **L6** | `N3` | `N2 N8 N16 N19` |
| **L7** | `I2` · `I7` · `N11` | `N3`, `N8`, `I8` |
| **L8** | `I3` · `I6` · `N18` | `I2`; `I7`; `I7 N1 N4 N16` |
| **L9** | `N7` | `N1 N3 N4 N5 N16 N18` |
| **L10** | `I13` | `N1 N4 N7` |
| **L11** | `I1` | **12 command sources**: `I3 I5 I6 I7 I9 I13 I14 N1 N7 N10 N21 N23` |

```mermaid
flowchart LR
  subgraph HW["L0 · hardware ingest"]
    I16["I16 vehicle IF"]; N12["N12 time"]; N14["N14 camera"]; N13["N13 lidar"]; N15["N15 ultrasonic"]; N17["N17 sensor health"]; N23["N23 joystick"]
  end
  N1["N1 gateway"]; N4["N4 ego state"]; N2["N2 HPC supervisor"]; N9["N9 actuator sup."]; I5["I5 stop op."]
  N16["N16 world model"]; I19["I19 AEB"]; I20["I20 collision det."]; N5["N5 corridor"]; N19["N19 ODD"]
  I9["I9–I12 nominal ctrl"]; I8["I8 validator"]; N10["N10 envelope"]
  N8["N8 fault mgr"]; N3["N3 state machine"]; I2["I2 decider"]; I3["I3 switcher"]; I7["I7 mrm_handler"]; I6["I6 e-stop op."]
  N18["N18 pull-over"]; N7["N7 MRM planner"]; I13["I13 pure pursuit"]; I1["I1 gate"]
  N12-->N1; I16-->N4; N1-->N4; N1-->N2; I16-->N2; I16-->N9; I16-->I5
  N14-->N16; N13-->N16; N15-->N16; N17-->N16; N13-->I19; N13-->I20; N15-->I20; N4-->I19
  N14-->N5; N16-->N5; N4-->N5; N14-->N19; N17-->N19; N4-->N19
  N4-->I9; N1-->I9; I9-->I8; N16-->N10; N19-->N10
  I8-->N8; I19-->N8; I20-->N8; N2-->N8; N5-->N8; N9-->N8; N16-->N8; N17-->N8
  N8-->N3; N2-->N3; N16-->N3; N19-->N3
  N3-->I2; N8-->I2; I2-->I3; N3-->I7; N2-->I7; I7-->I6; I7-->N18; N16-->N18
  N3-->N7; N5-->N7; N16-->N7; N18-->N7; N7-->I13
  I3-->I1; I5-->I1; I6-->I1; I7-->I1; I9-->I1; I13-->I1; N7-->I1; N10-->I1; N23-->I1
  I1-.feedback.->I16
```

### 2.3 What the dependency structure means for the plan

1. **The hubs are built interface-first.** `I1` (12 command sources) and `N8` (11 fault sources) sit
   at the bottom of the order, but every behaviour needs them. Each is built **early, with all of its
   ports declared**, and the ports are filled as producers arrive. An unconnected `I1` port is a
   source that never wins arbitration. An unconnected `N8` source is a row in the fault table with
   no producer yet. Neither blocks the other work packages.
2. **The message definitions are everyone's dependency.** Every edge is a typed topic, so
   `autoware_safety_island_msgs` (Part 3 of the design) and the E2E profiles come before any node:
   WP0.
3. **The B4 path is a closed sub-graph at the root of the order.** The nine nodes `N4 N3 N8 N17 I7 I6
   I1 I16 I5` consume no exteroceptive topic. Only `N17`'s camera-validity verdict reaches them,
   through `N8`. They are therefore built and demonstrated first (WP2–WP3). Every later WP adds
   capability *above* a floor that already works.
4. **Sensing is a parallel track.** `N13`–`N17` and `N16` sit at L0–L1 with no dependency on P0, as
   §12 of the design notes. WP5 runs alongside WP2–WP4 and joins at `N8`, `N3`, `N5` and `N7`.
5. **Behaviours are built in dependency order, not number order.** B3 needs `N18` and `N7`'s bounded
   path, but not `N5` (§9.4: pull-over deliberately leaves the lane), so it follows the sensing chain
   directly; with B4 it forms the design's minimal pull-over island. B1 needs `N19`, which needs the
   sensing chain, and is built with the guardian role (`I8`, `N5`, `N10`). B2 needs `N5`'s corridor
   and the B3 / B4 fork, so it comes last. The order is **B4 → B3 → B1 (+ guardian) → B6/B5 → B2**.

### 2.4 Design gaps that block a work package

The message-flow companion (§5 there) found places where V1.0 names a message but not one of its
ends. Each must be settled before the WP that implements it. This plan does not change the design.

| Gap | Blocks | Proposed handling |
| :-- | :-- | :-- |
| Remote / external command has no §8.1 interface row | WP3 (`I1` port), WP8 | Reserve the `I1` port in WP3; define the row before WP8 |
| `N17` and `N16` both declare the sensing blackout | WP3, WP5 | Ask the WG for one owner (and the open-decision-15 debounce) before WP3 exits |
| `N7` and `I7` both command the hazard lamps | WP3, WP4 | One owner, decided before WP4 |
| No node named as the odometry arbiter (HPC vs `N4`) | WP2 | Implement in `N4`, as the companion draws it; confirm with the WG |
| Who closes the longitudinal loop during an MRM (`N7` profile vs `I11` PID) | WP4 | Decide before WP4; §9.4 recommends `I11` |
| `N7` has two names | — | Use `si_mrm_planner` (§6.3, §9.4) |

---

## 3. Work packages

Each WP lists what it builds, what it depends on, how it is tested, and the demo or exit criterion.
Tests are summarised here and detailed in §4.

### 3.1 Sequence and tracks

```
Track A — authority and control   WP0 ─ WP1 ─ WP2 ─ WP3 ─ WP4 ─┬─ WP6 (B3) ─ WP7 (B1 + guardian) ─ WP8 (B6/B5) ─ WP9 (B2) ─ WP10
Track B — island sensing                 └──────── WP5 ─────────┘
Track C — HPC side (Autoware)      H1 H7 H2 H5 ─────────── H8 ──────── H4 H6 H3
```

### 3.2 The work packages

#### WP0: Foundations (no node depends on anything that is not here)

| | |
| :-- | :-- |
| Builds | `autoware_safety_island_msgs`: every *new* type in §8.1–§8.2 with fixed-capacity bounds (`SafetyCorridor`, `HpcCapability`, `OddStatus`, `HpcHeartbeat`, `PullOverRefuge`, `IslandState`, `SafetyWorldState`, `IslandSensorHealth`, `OddVerdict`, `FallbackAvailability`, `SafetyEnvelopeCommand`); `I4` command-mode types; **SI-E2E/A and /B as a configuration of nano-ros's built-in E2E protocol** (decision Q1: it covers both profiles, so no E2E library is written): Data ID per interface, counter width, CRC and length per profile, and the §8.1 age limits; one `*.contract.yaml` per node, taken from §8 and §9 (rates, age limits, partitions, the hazard `hpc_loss` with FTTI 70 ms); the test harness (scripted publishers, recorders, golden-trace comparison) |
| Depends on | Design V1.0 |
| Tests | Message size bounds (static); E2E: every row of the §8.4 threat table is detected (corruption, repetition, reordering, loss, delay, masquerade, wrong interface, truncation); the contract checker passes on the declared rate hierarchy and the 70 ms budget |
| Exit | Contracts check clean in CI; the E2E configuration passes the threat table |

#### WP1: Phase 0 on the S32Z280-400EVB

FreeRTOS + nano-ros were evaluated on another S32Z2 board, the X-S32Z27X-DC. The S32Z280-400EVB
has the same processor family, so WP1 has a **board bring-up step** but no platform port: the
evaluated setup is retargeted to this board's pin-out, Ethernet PHYs, CAN transceivers and flash
boot. Then WP1 puts the island's own structure on it. Detailed in
[WP0-WP3-SafetyFloor.md](WP0-WP3-SafetyFloor.md) §2.

| | |
| :-- | :-- |
| Builds | Core and partition map for the island (P0/P1 on lockstep cores, P2 on its own core with `N14`'s pixel stages on the DSP or Neon, P3/P3s/P4 on split cores), with a synthetic load in every partition that has no node yet; the Least-Cost branch profile; nano-ros on the HPC boundary speaking Autoware's own RMW directly, Cyclone DDS or zenoh, with no bridge (operator decision, 2026-12-18) and a provisional intra-island transport (Q3); target tracing; the HIL rig and the host build from the same configuration; **board bring-up** (FreeRTOS + nano-ros, Ethernet, CAN FD, boot from flash, retargeted from the X-S32Z27X-DC evaluation); **`I9`–`I12` retargeted from the evaluation island to the board** |
| Depends on | WP0; the S32Z280-400EVB delivered; the FreeRTOS + nano-ros setup evaluated on the X-S32Z27X-DC; Q10 (the board's Ethernet ports) |
| Tests | `I9`–`I12` closed loop against the Autoware planning simulator; OSQP iteration cap holds `I10` inside its budget; the P0/P1/P2 bands pass the nano-ros scheduling-matrix check (§9.3 risk 3); P3 overload and an `I10` overrun leave the **synthetic** P0–P2 loads at their periods (repeated with the real nodes in WP3 and WP4) |
| Exit | **Phase 0 reproduced on the board**: trajectory following on the island against unmodified Autoware; all partitions run at their §9.1 periods; tracing works end to end on the HIL rig |

#### WP2: Base layer, L0–L2 (the inputs of the safety core)

| | |
| :-- | :-- |
| Builds | `I16` golf-cart vehicle interface (CAN FD TX/RX, SI-E2E/B); `N12` time quality; `N1` E2E gateway (ingress + egress), **a thin adapter over nano-ros's E2E** that turns every verification failure into a safety event for `N8` (§8.4, §9.3 risk 4); `N4` ego-state estimator (wheel speed, steering, ESC yaw/accel; island IMU/GNSS; cross-check against the HPC reference); `N2` HPC supervisor (heartbeat, per-topic rate, latency, island-local `OperationModeAvailability`); `N9` actuator supervisor; `I5` stop-mode operator |
| Depends on | WP1. HPC side: **H1** (E2E egress), **H7** (heartbeat), **H2** (capability vector), **H5** (trajectory conditioner) |
| Tests | `N1`: every E2E failure is a safety event, never a dropped message; age limits per §8.1; a lost time base (`N12`) invalidates age checks. `N2`: three missed 100 Hz heartbeats is detected in ≤ 30 ms. `N4`: dead-reckoning drift against a reference trajectory; switches to island-only odometry on divergence. `N9`: commanded vs achieved mismatch and response-time faults are detected. `I16`: CAN FD timing, E2E on actuator commands and feedback |
| Exit | Island sees HPC liveness and its own ego state; fault events reach a stub `N8` |

#### WP3: The safety floor: authority core and B4 (design phase 1)

| | |
| :-- | :-- |
| Builds | `N8` fault manager (static fault tree, DTC store, reaction table; **all 11 source ports declared**, first sources `N1 N2 N9`, the FSI line); `N3` state machine (all states of §6.1; guards for B2/B3/B1 stubbed false); `I2`/`I3` static table-driven; `I7` with re-sourced availability; `I6`; **`I1` with all 12 ports declared** and its built-in stop; `N17` reduced to camera validity and the blackout declaration |
| Depends on | WP2 |
| Tests | State machine: every transition of §6.1, including `EMERGENCY_STOP` from **every** state with no guard; one-way transitions cannot be reversed. Gate: source arbitration per §10.4; built-in stop on selected-source timeout. `I7` ↔ `I6` `OperateMrm` service path (**phase-1 exit criterion of §9.3**). Fault-reaction budget ≤ 70 ms, measured with target tracing |
| Demo **D1** | **HPC loss and island blindness, on the bench.** The HPC heartbeat is cut: the island takes authority and stops the vehicle model on a bounded ramp. Then the camera is unplugged: B4 emergency stop, hazard lamps at entry, auto-park at standstill. Run on S32Z2 hardware-in-the-loop with the planning simulator as the HPC |
| Exit | The nine-node B4 path works and is measured inside budget |

#### WP4: Fallback control tier (part of design phase 2)

| | |
| :-- | :-- |
| Builds | `N7` MRM planner (bounded `Trajectory` ≤ 50 points; lateral-acceleration, steering-rate and jerk bounds); `I13` pure pursuit; `I11`/`I9` as the MRM longitudinal law (§9.4 recommendation); `I14` (optional). `I8` moves to WP7 with the rest of the guardian role (§9.4 excludes it from the minimal set) |
| Depends on | WP3 (`N3` activation, `I1` port); WP1 (`I9`–`I12`) |
| Tests | `I13` tracks `N7`'s path within the corridor bound; the two-tier switch happens within one cycle when `I10` overruns (the `I8`-reject trigger is added in WP7); `N7` never emits a profile outside its hard bounds; P3 is shed before P2 under overload; first T5 runs on the golf cart |
| Exit | **In-lane bounded stop** on a remembered trajectory after HPC loss |

#### WP5: Island sensing chain (design phase 3; parallel with WP2–WP4)

| | |
| :-- | :-- |
| Builds | `N14` vision guard (Ethernet camera, 640 × 400 mono, 15 Hz; classical IPM, gradient, line fitting, column scan; lane lines, road edge, drivable lateral space); `N13` scan guard (**3D LiDAR**, §1.3: corridor and near-field crop, ground segmentation, voxel downsample to a fixed-capacity `PointCloud2`; free space ahead, nearest in-path return, kerb height); `N15` proximity guard (5 ultrasonics); `N17` sensor health (full: frame rate, blockage, degradation); `N16` safety world model (conservative fusion, camera-anchored corridor, explicit **no-valid-source**); `I19` AEB on `N13`; `I20` collision detector on `N13` + `N15` |
| Depends on | WP1 (partition map; sensor I/O on the board); **open decision 8** (classical CV or a certified smart camera) settled for the camera chosen |
| Tests | Recorded and synthetic camera sequences with ground-truth lanes (detection rate, lateral error, latency; ≈ 0.3 Gop/s fits the budget); 3D LiDAR and ultrasonic replay; **`N13` holds its output bound and its P2 period at the sensor's full point rate on the board**; ground segmentation on slopes, ramps and kerbs; a low obstacle (below a 2D scan plane) is detected; fusion rules: any source can add a hazard, only the camera can create a corridor, lower ranks may only narrow; **blackout is distinguishable from an empty road**; AEB raises an ERROR for an in-path target at 30 km/h with the 13 m stopping distance of §9.5 |
| Exit | Obstacle-aware stop: the island stops for what it sees (WP4's stop now shortens for obstacles) |

#### WP6: B3, pull over (design phase 4)

| | |
| :-- | :-- |
| Builds | `N18` pull-over manager (`OperateMrm` server in the existing `pull_over_manager` slot; refuge go / no-go; the abort ladder; the **island-detected refuge** from `N14`, with the side ultrasonic pair able to disqualify it and the 3D LiDAR confirming the edge and measuring kerb height, which may disqualify the refuge but never approve it); `N7` lateral displacement path on the WP4 longitudinal ramp; `I7` selects the pull-over MRM; `N3`: on confirmed HPC loss the B3 branch is taken directly, because the `LANE_KEEP_HOLD` guard stays false until WP9 (a staging of the design's behaviour, not a change to it) |
| Depends on | WP4, WP5. HPC side: **H8** (refuge publisher). `N5` is not needed: §9.4 excludes it, since pull-over deliberately leaves the lane |
| Tests | The three search outcomes are kept apart (*found* / *positively none* → in-lane stop / *inconclusive* → B4) within `T_refuge`; each abort-ladder rung removes a requirement and never adds one; pull-over to the instrumented (kerb) side only; long indicator dwell and low lateral rate in place of rear-corner radar |
| Demo **D3** | **HPC lost and does not return: the golf cart pulls over** to a nominated refuge, and to an island-detected one when `H8` offers none |

#### WP7: B1, ODD degradation, and the guardian role (design phases 2 and 5)

| | |
| :-- | :-- |
| Builds | **Guardian role:** `I8` control validator (reject ⇒ switch to the fallback tier); `N5` corridor monitor (camera-anchored corridor from `N16`, refined by `H3` while fresh; lateral containment check of the HPC's trajectory during nominal driving); `N10` envelope monitor and `SafetyEnvelopeCommand`; `N2` compliance supervision. **B1:** `N19` ODD monitor (camera contrast + **lidar-versus-camera** divergence; IMU friction; asymmetric hysteresis; the ODD-switch demand, `T_ack`, `T_odd` and the two-part acceptance test) |
| Depends on | WP4, WP5, WP6. HPC side: **H4** (ODD reporter, declared domain), **H6** (island state client: carries the ODD-switch demand and the envelope to the HPC, edge F7), **H3** (map corridor for `N5`) |
| Tests | `I8` reject switches to the fallback tier within one cycle; `N5` flags a trajectory that leaves the corridor; visibility loss is detected, and a fog domain declared by the HPC **fails verification** on this branch, as §9.5 requires; `T_odd` expiry picks its successor in the §3.2 order (blackout → B4, otherwise → B3; **HPC lost → B3 until WP9 adds B2**); the HPC is constrained before it is overridden |
| Demo **D4** | Camera visibility degraded (fogged lens or occluder): the island demands an ODD switch, the HPC answers, and the island verifies the answer or escalates |

#### WP8: B6 joystick and B5 tele-operation

| | |
| :-- | :-- |
| Builds | `N23` local control (wired joystick, dead-man, `v_local`, `T_local`; local source outranks remote); B5 path: `N21` command-and-liveness interface, `N22` forwarding the camera's own encoded stream, both **as stubs against a test RCC**, because V1.0 defers the RCC communication design (§8.6) |
| Depends on | WP3 (`I1` ports); can start any time after WP3. The remote-command interface row (§2.4) must be defined |
| Tests | Every row of the §6.6 failure table: cable pulled, enabling switch released, link loss, video freeze, replayed or corrupted command, B6 pre-empting B5, camera lost during B5 ⇒ B4 |
| Demo **D5** | Operator drives the stopped vehicle off the road with the joystick at creep speed (B6) |

#### WP9: B2, lane hold after HPC loss

| | |
| :-- | :-- |
| Builds | `N3` `LANE_KEEP_HOLD` with `T_hold`, the latched ODD class and the fork to B3 / B4 (replacing WP6's direct HPC-loss → B3 branch); `N7` `v_hold` ramp (running minimum of five bounds, monotone non-increasing) on `N5`'s corridor (built in WP7); `N2` recovery verdict and hand-back; `N19`'s `T_odd` successor for HPC lost becomes B2 |
| Depends on | WP6, WP7. HPC side: no new node (`H3`, `H6` already in WP7) |
| Tests | Descent to `v_odd` = 30 km/h inside the hold window (50→30 km/h in 2.8 s at 2 m/s²); hand-back only after the full confirmation window; `T_hold` expiry forks to B3 with camera, B4 without; corridor lost ⇒ B4; D3 and D4 re-run through the new B2 branch |
| Demo **D2** | **HPC fails on a city road, the island holds the lane, the HPC comes back.** Run as software-in-the-loop, then on the golf cart at ≤ 30 km/h on a closed course |

#### WP10: Audit and options

| | |
| :-- | :-- |
| Builds | `N11` event recorder (pre/post-event ring buffer, UDS/DTC export, P4); `N20` object digest *(optional)* |
| Tests | Graded-reaction step 4 (audit) met; digest is conservative-only (never removes a hazard, never validates a corridor) and goes invalid on its carry-over bounds |
| Exit | **Required before any pilot** (§9.4: the recorder is not needed for a bench demo) |

### 3.3 HPC-side dependencies

| HPC node | Needed by | Purpose on the link |
| :-- | :-- | :-- |
| H1 `si_bridge_hpc` | WP2 | E2E egress, the only HPC writer to the island; uses the same nano-ros E2E profiles, so it is also a thin adapter |
| H7 `hpc_heartbeat` | WP2 | 100 Hz heartbeat, 20 ms age |
| H2 `hpc_capability_reporter` | WP2 | Fixed-size capability vector |
| H5 `hpc_trajectory_conditioner` | WP2 | 250-point bounded trajectory |
| H8 `hpc_refuge_publisher` | WP6 | Lawful refuge for `N18` |
| H6 `hpc_island_state_client` | WP7 | Island verdict, ODD-switch demand and envelope back into the AD API |
| H3 `hpc_corridor_publisher` | WP7 | Map corridor for `N5` |
| H4 `hpc_odd_reporter` | WP7 | Declared domain for the B1 exchange |
| H9 `hpc_shadow_control_monitor` | optional | Field monitoring only |

### 3.4 Minimal pull-over island

§9.4 and §12 recommend the shortest path to a demonstrable L4 fallback: phases 1, 3 and 4 reduced
to their mandatory nodes, deferring the guardian role. On S32Z2 that is **WP2 + WP3 + WP4 (`N7`,
`I13`, `I9`/`I11`/`I12`) + WP5 + WP6 (`N18`)**, which delivers D1 and D3. It is 21 mandatory nodes
with `N13` in place of `N6`, plus the 3 recommended. The plan builds it first. The guardian role and
B1 (WP7) come next, then B6 / B5 (WP8); lane hold (WP9) is built last, on top of the corridor
monitor that WP7 already provides.

---

## 4. Testing

### 4.1 Test levels

| Level | Where | What it proves | Used from |
| :-- | :-- | :-- | :-- |
| **T1 Unit** | Host | Node logic against its specification. Migrated nodes bring their Autoware test suites with them; new nodes get tests written from the §6 tables | WP0 |
| **T2 Node-in-the-loop** | Host build: FreeRTOS POSIX port, or nano-ros on POSIX | One node with scripted inputs and golden output traces; contract terms (rate, age, latency) checked by the contract tooling; feedback edges stubbed (§2.1) | WP2 |
| **T3 Software-in-the-loop** | Autoware planning simulator as the HPC + island as a host build, Cyclone DDS or zenoh | Behaviours end-to-end, with every edge closed. The setup already used for the evaluation island | WP3 |
| **T4 Hardware-in-the-loop** | S32Z280-400EVB + HPC PC + CAN FD vehicle simulator + sensor replay | Timing on the real target: target traces, the ≤ 70 ms reaction budget, partition isolation under overload, memory fit | WP1 |
| **T5 Vehicle** | NTU golf cart, closed course, ≤ 30 km/h, fair weather | The Least-Cost ODD as claimed | WP4 |

T4 is available once the S32Z280-400EVB is in the lab and WP1's bring-up is done. Until then, WP0
and the T1–T3 host work do not need the board, so the board does not block the critical path. One board is shared by every work package, so T2 and T3 on the host build carry
the day-to-day regression load, and T4 runs on merge and for timing measurements.

Section 5 plans the infrastructure that runs T3 and T4 with Autoware in the loop, as a CI job.

### 4.2 Fault-injection matrix

Taken from the design's Part 4 list (§12) and the §6.6 failure table, restricted to this branch.

| Fault | Injected at | Expected response | Verified in |
| :-- | :-- | :-- | :-- |
| HPC hang (heartbeat stops) | HPC process suspended | `N2` detects ≤ 30 ms; authority to the island; bounded stop (WP4), pull-over (WP6), B2 (WP9) | WP3, WP6, WP9 |
| HPC link flood | Traffic generator on TSN | Rate limits hold; P0 unaffected | WP2 |
| Stale trajectory | Delay injector | `N1` age reject → last valid trajectory → `N7` profile | WP2, WP4 |
| E2E corruption, replay, masquerade | Frame mutator | Safety event to `N8`; never a silent drop | WP0, WP2 |
| Actuator non-response | CAN FD simulator | `N9` → B4; during B4 → gate built-in stop + FSI line | WP3 |
| Camera lost | Unplug / blank frames | `N17` blackout → B4 from **any** state | WP3, WP5 |
| All island sensors blind at once | Every sensor stream cut | B4, unchanged; the nine-node path consumes no exteroceptive topic | WP5 |
| Lidar lost | Unplug | AEB disarmed and recorded; camera behaviours continue | WP5 |
| Ultrasonic lost | Unplug | No tight-to-kerb end; stop within the shoulder | WP6 |
| FSI `SOC_ERROR` | GPIO driven | Highest-priority fault, ≤ 1 ms detection | WP3 |
| Power loss of the HPC | Supply cut | As HPC hang | WP6, WP9 |
| Overload of the island | CPU hog in P3 / P3s | P3 shed first; P0–P2 keep their periods | WP4 |
| Visibility loss | Fogged lens / occluder | `N19` demand; fog domain fails verification | WP7 |
| Joystick cable pulled, enabling switch released | Hardware | Immediate stop, `I6` then `I5` | WP8 |
| RCC link loss mid-B5 | Test RCC | In-lane stop, or B4 without the camera | WP8 |

### 4.3 Evidence carried forward to the safety case

- The contract checker's verdicts in CI (rates, budgets, ladders that terminate), per commit.
- Timing traces from the target for every reaction path in the table above.
- nano-ros's own verification evidence for its E2E protocol (Kani / Verus), inherited for SI-E2E/A and /B (Q1).
- nano-ros's allocation-site report (`rmw-alloc-sites.py`) for the T0 partition (§9.3).
- Structural coverage and static-analysis results for P0 and P1 code, to the level the ASIL
  allocation in Part 4 requires.

---

## 5. Test infrastructure: Autoware and the island in the loop

The design claims that, when the HPC fails, the island brings the vehicle to a safe state within
70 ms of island reaction (design section 9.2; the budget is preliminary, to be reconciled with the FTTI in Part 2
of the design). Unit tests, Autoware's scenario tests and board bench tests each observe only part
of that loop. This section plans the infrastructure that tests the claim where it lives, **in the
loop**: a simulator, Autoware on the HPC side, the island and an injected fault, run and graded as a
CI job. It is the executable form of the fault-injection matrix of section 4.2.

| | |
| :-- | :-- |
| Status | Proposal. The loop already runs by hand on a lab rig (section 5.1), and one case is specified end to end (section 5.5). No measurement of the L4 island is reported yet; the budget figures quoted here are the design's |
| Relation to section 4.1 | Not a new test level. It is how T3 and T4 are run with Autoware in the loop: the host and emulator tiers are T3 with a full Autoware and a simulated vehicle; the board tier is T4 with the same scenario and the same judges |
| Where it lives | `ci/` and the self-hosted `integration` lane; [testing.md](testing.md) lists the lanes |
| Slides | [2026-12_l4_test_infrastructure.pdf](../slides/2026-12_l4_test_infrastructure.pdf): the five-slide deck this section is written from (Reference Design WG, December 2026), to download |

### 5.1 The lab rig today

![The lab rig: a laptop running the CARLA 1.0 server, a Jetson AGX Orin as the HPC with Autoware 2.1.0 in RViz, and an NXP S32K344 board as the safety island](figures/test-rig.jpg)

| Computer | Runs |
| :-- | :-- |
| Laptop, RTX 4070 Laptop GPU (Ubuntu) | CARLA 1.0, scensim, the vehicle gate |
| Jetson AGX Orin, the HPC | Autoware 2.1.0, the heartbeat, the fault injector |
| NXP S32K344 board, the island | Zephyr with nano-ros, on a 921,600 Bd serial link; flashed through an SWD probe |

**The rig is a lab demonstrator for an L3 takeover, not the L4 island.** Its island is an S32K344
(Cortex-M7) on a serial link, where L4 targets the S32Z2 (Cortex-R52) on Ethernet. Its measured
detection times belong to that island and that link, and are not quoted as L4 results.

What the rig taught, carried into the CI design:

- One Autoware start per scenario costs about 100 s on the rig. scensim's in-place ego reset removes
  it.
- The vehicle gate arms only after the island reports `NORMAL`, because the island boots in its
  safe state.
- Flashing through the probe fails transiently and needs a bounded retry.

### 5.2 One loop; every edge is an existing interface

![The test loop: a risk scenario triggers the fault injector; scensim feeds Autoware; Autoware's commands go to the safety island, which alone drives the vehicle side; judges collect the logs of every part](figures/test-loop.png)

| Part | Role |
| :-- | :-- |
| Risk scenario | OpenSCENARIO (`.xosc`); triggers the fault at its onset |
| Fault injector | Process freeze and link mutator |
| scensim | Connects the simulator to Autoware. The simulator is one key of the testbench: `simulator: carla \| isaac` in `testbench.yaml` |
| Autoware 2.1.0 | The HPC side |
| Safety island | **One image** on three tiers: a host process (`nros run host`), the emulator (`nros run <image>`), the board (`nros flash <image>`) |
| Vehicle side | In simulation, the vehicle gate, which turns the island's actuator commands into CARLA vehicle control. On a vehicle, the car's circuits: motor, brake, steering, lamps |
| Judges | Programs over the logs of a finished run; their expectations come from the island's tables |

| Edge | Interface |
| :-- | :-- |
| Risk scenario -> fault injector | OpenSCENARIO `CustomCommandAction` |
| Fault injector -> Autoware | `cgroup.freeze`: the cgroup v2 freezer stops the Autoware process tree, without root. t0 is recorded when the kernel reports it frozen |
| Fault injector -> HPC link | The link mutator, on the messages from Autoware to the island |
| scensim -> Autoware | ROS 2 topics over `rmw_zenoh`: the sensors and `/clock` |
| Autoware -> island | Control commands and the HPC-link messages, with end-to-end protection, over zenoh |
| Island -> vehicle side | Actuator signals. On the board tier the command leaves on CAN FD, as the command stage of design section 9.2 assumes, and reaches the gate through an adapter on the host |
| Vehicle side -> scensim | The vehicle interface |
| scensim, Autoware, island -> judges | The scenario runner log, rosbags of the HPC side, the island's trace |

**Autoware reaches the vehicle only through the island.** Its control commands and the HPC-link
messages go to the island, and the island alone drives the actuators. There is no edge from Autoware
to the vehicle gate, so a frozen Autoware can neither command the vehicle nor block the island's
stop.

**Judges never replace the scenario's verdict.** As in scensim, a judge's verdict is recorded beside
the scenario's own, never in its place.

### 5.3 From emulator to board: only the target changes

| | 1. Lab rig, today | 2. CI: one GPU machine | 3. CI with the board |
| :-- | :-- | :-- | :-- |
| Where | Three computers on a table | In a lab or in a cloud | A host with the EVB attached |
| Simulator | Laptop, RTX 4070: CARLA 1.0, scensim | CARLA 1.0 container, or a remote CARLA (`carla.host`) | As in 2 |
| HPC | Jetson AGX Orin: Autoware 2.1.0 | Runner container: Autoware 2.1.0 | As in 2 |
| Safety island | S32K344 board: the L3 demonstrator's island | Host process or QEMU: **the L4 image**, Cortex-R52, FreeRTOS | S32Z280-400EVB: **the same L4 image**, on silicon |
| Island link | Serial, 921,600 Bd; zenoh-pico | zenoh; loopback or user-mode network | zenoh over Ethernet; the command back over CAN FD |
| Started by | Service units and `west flash`; by hand, per run | `nros run <image>`; the workflow, per job | `nros flash <image>`; the workflow, per job |

**Unchanged across the three:** the scenario (`.xosc`), the fault injector, the HPC-link messages
and the judges.

- **Column 2 is the first CI target.** Everything runs in containers on one machine, which removes
  clock synchronisation across hosts from every tier except the board.
- **Column 3** adds a host with the S32Z280-400EVB; it may be the same machine. Columns 2 and 3 run
  the L4 image; the island of column 1 is a different board and a different design.
- **The island is one image.** `nros run` starts it on a host or on the board's emulated twin,
  `nros flash` on the silicon, as the board package declares. The emulator is the MPS3-AN536 board,
  the S32Z2's emulated counterpart: the same Cortex-R52, FreeRTOS port and toolchain. The S32Z2
  board package gains its flash and console entries when the EVB is available, following a board
  that already declares both targets; the island additionally supplies the board's Ethernet driver
  glue.
- **The simulator is one key.** `simulator` is a required key of scensim's `testbench.yaml`
  (`carla`, `isaac`, or none with a world server of one's own). CARLA's host, port and start mode
  are host settings, so the same testbench runs against a local or a remote CARLA.

### 5.4 In GitHub Actions: one case, one input, one run page

![The CI workflow: a pull request runs the hosted gate; a label, the merge queue, the nightly schedule or a manual dispatch run the hpc-lost scenario job on the l4si-integration or l4si-hil runner; the reviewer sees a job summary, artifacts and a nightly trend](figures/test-workflow.png)

| Trigger | Job | Runner pool |
| :-- | :-- | :-- |
| Pull request | `gate`: unit tests, harness, image builds | GitHub-hosted |
| Label `run:integration`, merge queue, nightly schedule, manual dispatch | The scenario job; the first is `hpc-lost` | `l4si-integration`: a GPU host with CARLA, Autoware and the host or emulated island. `l4si-hil`: the board host, with probe, Ethernet and CAN FD |

| What a reviewer sees | Content |
| :-- | :-- |
| Required check | The verdict of `gate` |
| Job summary | A verdict per judge, the event timeline, a 20 s clip |
| Artifacts | The run directory and the trace |
| Nightly trend | Latency p95 and pass rate |

The input `island: host | emulator | board` selects the tier; the scenario and the judges are
shared. The scenario job has five steps:

| Step | Does |
| :-- | :-- |
| 1. Stack up | scensim and Autoware |
| 2. Island up | `nros run`, or `nros flash` on the board |
| 3. Run the cell | `scensim run`, with the fault at the scenario's onset |
| 4. Judge | Expectation, outcome, latch |
| 5. Report | Summary and artifacts |

Rules of the lane:

- The hosted `gate` (unit tests, harness, image builds) stays as it is.
- The integration check becomes **required in the merge queue only after it has been stable**.
- The board job reports a trend and **never blocks a merge**.
- A run that fails to start its stack is an **error** and may be retried. A failed judge is a
  **finding** and is not.

### 5.5 The first case: HPC loss

The case follows the HPC-loss row of the D1 scenario table
([WP0-WP3-SafetyFloor.md](WP0-WP3-SafetyFloor.md) section 5) and the HPC-hang row of section 4.2. Autoware is
frozen while it drives at 30 km/h on a straight road, and is thawed later in the run.

| The run passes when | Judged on |
| :-- | :-- |
| The island raises the HPC-loss fault itself | Every tier |
| The island stops the vehicle in its lane | Every tier |
| The vehicle stays stopped after Autoware returns. The thaw tests the latch: an island in B4 must not hand authority back when the HPC returns | Every tier |
| Detect, decide and command meet 30, 20 and 20 ms (design section 9.2) | **The board only** |

- **Detection is timed from the last good heartbeat**, because design section 9.2 counts it as three missed
  100 Hz heartbeats. The injector's t0 is kept for the end-to-end figure.
- **Host and emulator timing is recorded, never judged.** Only the board's timing is evidence.

### 5.6 From one case to the matrix

- A **cell** of the matrix is stored as a scensim sample record with its seeds, so any run can be
  replayed and coverage can be counted per behaviour.
- **Fixed suites gate merges.** Sampled and search campaigns run off the merge path and feed a
  report per release.
- Each cell can also run **with the island absent**, which measures what the island adds over
  Autoware's own fail-safe.

### 5.7 Open points

- The log format that the judges read is not yet designed.
- The S32Z2 board package has no flash and console entries until the EVB is available, and the
  island still has to supply the board's Ethernet driver glue (section 5.3). Both are needed by the board
  tier.
- No timing of the L4 island has been measured; the first evidence comes from the board tier.

---

## 6. Decisions

### 6.1 Taken

| # | Decision | Consequence for the plan |
| :-- | :-- | :-- |
| Q1 | **nano-ros's built-in E2E protocol satisfies SI-E2E/A and /B** (§8.4, §9.3 risk 4) | WP0 configures the profiles instead of writing an E2E library; `N1` and `H1` are thin adapters; the island inherits the middleware's own verification evidence for the protocol |
| Q2 | **Rust on the safety island**: the new island nodes are written in Rust on nano-ros | New `N*` nodes are `no_std` Rust (R4 and D5's memory-safety requirement met at the language level); node logic is shared Rust crates, per [ARCHITECTURE.md](ARCHITECTURE.md) |

### 6.2 Still open

| # | Question | Needed by |
| :-- | :-- | :-- |
| Q3 | Intra-island transport for P0 (open decision 7). WP1 records a provisional choice; final before WP3 timing is measured | WP1 (provisional), WP3 |
| Q4 | Camera: classical CV or certified smart camera (open decision 8) | WP5 |
| Q5 | Blackout owner and debounce (§2.4 above; open decision 15) | WP3 |
| Q6 | The remaining §2.4 gaps: hazard-lamp owner, MRM longitudinal owner, odometry arbiter | WP2–WP4 |
| Q7 | Sensor placement on the golf cart (open decision 21(c)), now including the 3D LiDAR's mounting and field of view | WP5 |
| Q8 | Do the migrated `I*` nodes stay C++ ports? **Proposed: yes**; only the new `N*` nodes are Rust (see [WP0-WP3-SafetyFloor.md](WP0-WP3-SafetyFloor.md) §6) | WP0 |
| Q9 | The lab's 3D LiDAR: model, Ethernet interface and speed, point rate, field of view, minimum range, multi-echo, time sync. Sets `N13`'s budget and the S32Z2 Ethernet port it needs | WP5 |
| Q10 | Ethernet on the S32Z280-400EVB: the board has two 1 Gbps ports, and the island needs three links (HPC, camera, LiDAR). The PHY types fitted (the camera needs 100BASE-T1) and whether the S32Z280's internal TSN switch reaches a third port through the S32X-MB extension board. Check against UG10272 | WP1 (HPC, camera), WP5 (LiDAR) |
