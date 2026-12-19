# E2E configuration: SI-E2E/A and /B on nano-ros

|                 |                                                                                                                                                                             |
| :-------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Status          | **Implemented** for the HPC link on zenoh; Data ID, the CAN FD link and the RMW question are open (sections 5 and 6)                                                        |
| Design baseline | Release V1.0, sections 8.1-8.4; message-flow catalogue section 3                                                                                                            |
| Plan            | [PLAN-S32Z2.md](../PLAN-S32Z2.md) WP0 and decision Q1; [WP0-WP3-SafetyFloor.md](../WP0-WP3-SafetyFloor.md) sections 1.2 and 3 (`N1`); issue #17                             |
| nano-ros        | nightly-2026-12-12 (`nros-toolchain.toml`); its E2E protocol is nano-ros RFC-0028 ("E2E Safety Protocol Integration Analysis", section 7 "As built") and `nros_rmw::safety` |

Decision Q1 says nano-ros's built-in E2E protocol covers SI-E2E/A and /B, so
WP0 configures it instead of writing an E2E library, and `N1` (ingress) and
`H1` (egress) are thin adapters over it. This page records the configuration,
what the protocol does and does not cover today, and the test that checks it.

## 1. Where each fact lives

| Fact                                                                 | Source                                                                                                   |
| :------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------- |
| E2E on or off, per image                                             | `features = ["safety"]` of each zenoh `[image.<id>]` in `src/autoware_safety_island_bringup/system.toml` |
| Profile (A or B) and Data ID per interface row of sections 8.1-8.3   | `src/autoware_safety_island_bringup/config/e2e.yaml`, `interfaces`                                       |
| What each profile asks for: Data ID, counter, length, timestamp, CRC | the same file, `profiles` (design section 8.4)                                                           |
| What nano-ros puts on the wire                                       | the same file, `carrier`                                                                                 |
| Rate of a row                                                        | the topic's `rate` in the contracts                                                                      |
| Age limit of a section 8.1 row                                       | the `max_age` of `N1`'s subscription in `launch/nodes/si_safety_gateway.contract.yaml`                   |

`N1`'s contract now carries every section 8.1 row, the trajectory, corridor,
operation mode, refuge and object list included, so that it is the one source
of every age limit. Their verified outputs have no consumer in the safety
floor yet; `safety_floor.contract.yaml` acknowledges that.

Two checks keep the sources in step:

- `scripts/check_e2e.py` (`contract-check`): `system.toml` declares `safety`
  on an RMW that carries it; every row's Data ID fits its profile and is
  unique; the section 8.1 rows are exactly the topics `N1` age-limits; every
  topic `N1` sends to the HPC has a section 8.2 row.
- The WP0 harness reads `e2e.yaml` and `N1`'s contract
  (`si_platform_host::harness::E2eConfig`), so the HPC stub's rates, age
  limits, profiles and Data IDs are the bringup's, not a copy.

## 2. What the switch does

With `features = ["safety"]` the build sets `NROS_SAFETY_E2E` and the
`safety-e2e` feature of the runtime. Every publisher then appends a CRC-32
(the Ethernet CRC, over the CDR payload) to the 33-byte zenoh attachment that already
carries a 64-bit sequence number, a 64-bit publication timestamp and the
16-byte publisher GID. A validated subscription (Rust: `.safety()` on the
subscription, read through `CallbackCtx::integrity()`; C++:
`nros_cpp_subscription_register_validated`) reports per sample
`IntegrityStatus { gap, duplicate, crc_valid, publisher_changed, age_ms, stale }`,
which is valid only for a checked, matching CRC with no gap, no duplicate
and not stale. `stale` judges the age (receiver wall clock minus the
publication timestamp of the attachment) against the `max_age` of the
subscription's topic in its contract; an age that cannot be judged is
stale. A sample from another publisher GID than the tracked one
re-baselines the sequence and is reported as `publisher_changed`, which does
not make it invalid. A sample is always delivered; the subscriber decides. `N1` turns every invalid verdict into an
`E2E_VERIFY_FAIL` `FaultEvent` for `N8` (edge B15), never a silent drop
(design section 8.4).

Only the zenoh backend carries the protocol. nano-ros refuses to build an
image that declares `safety` on another RMW, and `check_e2e.py` says so first;
it also fails a zenoh image without `safety` and lists every image on another
RMW as running without E2E.

## 3. Profiles against the carrier

| Field (section 8.4) | SI-E2E/A                 | SI-E2E/B         | nano-ros nightly-2026-12-12, both profiles                  | Holds?                                   |
| :------------------ | :----------------------- | :--------------- | :---------------------------------------------------------- | :--------------------------------------- |
| Data ID             | 16-bit                   | 8-bit            | none; a 128-bit random publisher GID, a change re-baselines | **no** (G1)                              |
| Sequence counter    | 8-bit                    | 4-bit            | 64-bit, checked for gaps and duplicates                     | yes, wider                               |
| Length              | 16-bit                   | implicit (fixed) | none; the CRC covers the whole received payload             | yes for truncation; no length field      |
| Timestamp           | 64-bit gPTP              | 32-bit ms        | 64-bit publication time, against the contract `max_age`     | yes, on the publisher's clock (Q5)       |
| CRC                 | CRC-32, header + payload | CRC-8            | CRC-32 over the payload only                                | payload yes; attachment not covered (G2) |
| Overhead            | 17 bytes                 | 6 bytes          | 37 bytes (33 already sent without E2E, plus 4)              | larger; irrelevant on Ethernet           |

The carrier is one profile, stronger than A and B in counter and CRC width,
with no per-topic parameter. A and B differ only in what the design asks;
`e2e.yaml` keeps the profile per row so that `N1` and `H1`, and a later
carrier with per-topic profiles, read it from one place.

## 4. The threat table

Design section 8.4 lists what every safety-relevant message must let the
receiver detect. `platforms/host/tests/e2e_threats.rs` runs each row on every
section 8.1 interface, at the rate, age limit and Data ID the bringup
configures, through `E2eCheck`: nano-ros's verdict (the sequence and age
rules of its `SafetyValidator` and the CRC result), then `N1`'s Data ID
check.

| Threat (section 8.4)              | Detected by                                                    | Test                                                   |
| :-------------------------------- | :------------------------------------------------------------- | :----------------------------------------------------- |
| Corruption                        | nano-ros CRC-32                                                | `corruption_is_detected`                               |
| Unintended repetition             | nano-ros sequence (duplicate)                                  | `repetition_is_detected`                               |
| Incorrect sequence, reordering    | nano-ros sequence (gap, then duplicate)                        | `reordering_is_detected`                               |
| Loss                              | nano-ros sequence (gap)                                        | `loss_is_detected`                                     |
| Unacceptable delay, staleness     | nano-ros `stale`: attachment stamp against the row's `max_age` | `delay_past_the_age_limit_is_detected` (boundary)      |
| Insertion, masquerade             | Data ID: **not carried** (G1)                                  | `masquerade_and_wrong_interface_are_detected`, ignored |
| Addressing error, wrong interface | Data ID: **not carried** (G1)                                  | the same, ignored                                      |
| Truncation, malformed payload     | nano-ros CRC-32 over the received payload                      | `truncation_is_detected`                               |

Six of the eight rows are detected. The ignored test passes once the carrier
carries a Data ID and `carrier.data_id` in `e2e.yaml` is `true`;
`without_a_data_id_a_foreign_frame_passes` states today's gap as a test and
stops applying at the same moment.

The harness models the frame (counter, stamp, CRC verdict, Data ID), not its
bytes: nano-ros's crates are not on a registry the workspace's `cargo test`
can reach, so the test cannot call `SafetyValidator` itself. The sequence
rule is copied from nano-ros RFC-0028 section 6 and its source, and `N1`'s
own tests, which link nano-ros, run against the same table.

## 5. Gaps in nano-ros nightly-2026-12-12

G3 (no freshness check in the verdict) and G6 (no resynchronisation after a
publisher restart) of nano-ros 0.6.0-nros11 are closed in this release: the
verdict carries `stale` and `publisher_changed` (section 2).

| #   | Gap                                                                                                                                                                                                  | Effect here                                                                                                 |
| :-- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------- |
| G1  | No Data ID: the CRC has no per-interface seed and the attachment no ID field; the publisher GID is random, and a new one re-baselines the sequence (`publisher_changed`) without failing the verdict | Masquerade and wrong-interface frames with a valid counter pass; two threat rows are not detected           |
| G2  | The CRC covers the CDR payload, not the attachment (counter, timestamp, GID)                                                                                                                         | A corrupted counter shows as a gap or duplicate; a corrupted attachment timestamp skews the `stale` verdict |
| G4  | Zenoh only. Cyclone DDS, XRCE-DDS and uORB have no carrier, and an image declaring `safety` on them is refused (nano-ros RFC-0028 section 7)                                                         | The WP1 HPC boundary is Cyclone DDS (implementation-conventions.md C3, #22): no E2E there today             |
| G5  | No CAN FD profile: a fixed-length frame with CRC, counter and Data ID, and a raw FlexCAN helper (nano-ros issue 2573, open)                                                                          | The section 8.3 rows (F4 actuator commands, A13 feedback) are configured here and carried by `I16`          |

## 6. Open questions for the design owner

1. **Q1 as stated does not hold in full.** The protocol covers corruption,
   repetition, reordering, loss and truncation on zenoh; Data ID (G1), the
   CAN FD link (G5) and a non-zenoh RMW (G4) are not covered. Keep Q1 and
   wait for nano-ros, or let `N1`/`H1` add a Data ID themselves?
2. **Profile of the section 8.2 rows.** Section 8.2 names none; `e2e.yaml`
   gives all twelve egress rows profile A, as for every Ethernet,
   variable-length row (WP0-WP3-SafetyFloor.md section 1.1 says /A for the
   new types).
3. **Profile B on the object list.** Section 8.1 gives the optional
   `PredictedObjects` row SI-E2E/B, whose length is implicit and fixed, for a
   variable-length message.
4. **Data ID values.** The design fixes the widths only; the numbers in
   `e2e.yaml` are provisional (A from 0x0101, B from 0x01, unique over both).
5. **Timestamp source.** Profile A asks for a 64-bit gPTP stamp. The
   `stale` verdict reads the carrier's publication timestamp, the
   publisher's wall clock against the island's, so it holds only while the
   two clocks agree; the island's time base is valid only while `N12`
   reports it (A3). Should `N1` disregard the freshness verdict while `A3`
   is invalid?
6. **Vehicle status topic.** Section 8.2 writes
   `/vehicle/status/control_mode_status`; the contracts use Autoware's
   `/vehicle/status/control_mode`, and so does `e2e.yaml`.
