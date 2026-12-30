# E2E configuration: SI-E2E/A and /B on nano-ros

|                 |                                                                                                                                                                                  |
| :-------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Status          | **Implemented** for the HPC link on zenoh, as SI-E2E companion frames; the CAN FD link and the RMW question are open (sections 5 and 6)                                          |
| Design baseline | Release V1.0, sections 8.1-8.4; message-flow catalogue section 3                                                                                                                 |
| Plan            | [PLAN-S32Z2.md](../PLAN-S32Z2.md) WP0 and decision Q1; [WP0-WP3-SafetyFloor.md](../WP0-WP3-SafetyFloor.md) sections 1.2 and 3 (`N1`); issues #17, #25                            |
| nano-ros        | the pinned release (`nros-toolchain.toml`); its companion frame check is `nros_rmw::companion`, its image-wide E2E fault sink `nros::companion::set_fault_hook` (nano-ros #7719) |

Decision Q1 says nano-ros's E2E covers SI-E2E/A and /B, so WP0 configures it
instead of writing an E2E library. The island's consumers subscribe the HPC's
topics themselves and nano-ros checks every frame in the transport; `N1` is
the reporter of what the transport refuses or judges. This page records the
configuration, what the protocol does and does not cover today, and the tests
that check it.

## 1. Where each fact lives

| Fact                                                    | Source                                                                                                      |
| :------------------------------------------------------ | :---------------------------------------------------------------------------------------------------------- |
| E2E on or off, for every image                          | `[system] features = ["safety"]` in `src/autoware_safety_island_bringup/system.toml`                        |
| Data ID of a section 8.1 or 8.2 interface, and its rate | `topics.<t>.e2e.data_id` and `rate` in `src/autoware_safety_island_bringup/launch/interfaces.contract.yaml` |
| Profile (A or B) per interface row of sections 8.1-8.3  | `src/autoware_safety_island_bringup/config/e2e.yaml`, `interfaces`                                          |
| Data ID of a section 8.3 (CAN FD) row                   | the same file, `interfaces.actuator_gateway`                                                                |
| What each profile asks for                              | the same file, `profiles` (design section 8.4)                                                              |
| What the carrier puts on the wire                       | the same file, `carrier`                                                                                    |
| How an image carries a topic                            | `realization.topics.<t>.e2e.carrier` in the platform file beside its launch file                            |
| Age limit of a section 8.1 row                          | the `max_latency` beside `e2e: required` on each subscriber's contract row                                  |

A section 8.1 row no island node subscribes yet (the trajectory, corridor,
acceleration, refuge and object list) has no age limit stated: the limit is
the receiver's, and it comes with the consumer.

Two checks keep the sources in step:

- `scripts/check_e2e.py` (`contract-check`): `system.toml` declares `safety`
  on an RMW that carries it; the section 8.1 and 8.2 rows of `e2e.yaml` are
  exactly the topics `interfaces.contract.yaml` declares outside the island;
  every Data ID fits its profile and is unique; every subscriber of a section
  8.1 topic states `e2e: required` and one age limit; every platform file of a
  launch file that includes the interfaces states their carrier.
- The WP0 harness reads `e2e.yaml`, `interfaces.contract.yaml` and the node
  contracts (`si_platform_host::harness::E2eConfig`), so the HPC stub's
  rates, age limits, profiles and Data IDs are the bringup's, not a copy.

## 2. What the switch does

With `features = ["safety"]` the build sets the `safety-e2e` feature of the
runtime. A topic with a Data ID whose image's platform file states
`carrier: companion` travels twice: as itself, and as a companion frame on
`/si/e2e<topic>` (`std_msgs/msg/UInt8MultiArray`): a 19-byte header (Data ID
u16, counter u8, length u32, publication time u64 ns, CRC-32 over the header
and the payload) and the CDR payload. A stock HPC node sends it through a
preloaded library; a nano-ros publisher sends it itself. A subscription on
the topic subscribes the companion topic, and its backend refuses a frame
whose length, CRC or Data ID is wrong, and judges the counter (lost,
repeated) and the age against the subscriber's `max_latency`. A plain
subscription is never handed a repeated or late message.

Every frame refused or judged is handed to the image's fault sink. `N1`
installs it and turns each into one `E2E_VERIFY_FAIL` `FaultEvent` for `N8`
(edge B15), never a silent drop (design section 8.4); a plain subscription
on a topic its subscriber requires (`e2e: required`) stands only once the
sink is installed (autoware_si_safety_gateway README).

Only the zenoh backend carries the protocol. nano-ros refuses to build an
image that declares `safety` on another RMW, and `check_e2e.py` says so first.

## 3. Profiles against the carrier

| Field (section 8.4) | SI-E2E/A                 | SI-E2E/B         | companion frame, both profiles                                | Holds?                             |
| :------------------ | :----------------------- | :--------------- | :------------------------------------------------------------ | :--------------------------------- |
| Data ID             | 16-bit                   | 8-bit            | 16-bit, under the CRC                                         | yes                                |
| Sequence counter    | 8-bit                    | 4-bit            | 8-bit per publisher; a long outage re-syncs on the timestamp  | yes                                |
| Length              | 16-bit                   | implicit (fixed) | 32-bit, checked against the frame                             | yes, wider                         |
| Timestamp           | 64-bit gPTP              | 32-bit ms        | 64-bit publication time, against the subscriber's limit       | yes, on the publisher's clock (Q5) |
| CRC                 | CRC-32, header + payload | CRC-8            | CRC-32 over the header and the payload                        | yes                                |
| Overhead            | 17 bytes                 | 6 bytes          | 19 bytes of header, and the frame wrapper, beside the message | larger; irrelevant on Ethernet     |

The carrier is one profile, at least as strong as A and B, with no per-topic
parameter. `e2e.yaml` keeps the profile per row so that a later carrier with
per-topic profiles reads it from one place.

## 4. The threat table

Design section 8.4 lists what every safety-relevant message must let the
receiver detect. `platforms/host/tests/e2e_threats.rs` runs each row on every
section 8.1 interface, at the rate, age limit and Data ID the bringup
configures, through `E2eCheck`, the harness's model of the companion frame
check; `platforms/host/tests/safety_gateway.rs` runs the same table through
the fault sink's queue to `N1`'s events, one per frame the check does not
pass.

| Threat (section 8.4)              | Detected by                                             | Test                                              |
| :-------------------------------- | :------------------------------------------------------ | :------------------------------------------------ |
| Corruption                        | CRC-32 (refused)                                        | `corruption_is_detected`                          |
| Unintended repetition             | counter (repeated)                                      | `repetition_is_detected`                          |
| Incorrect sequence, reordering    | counter (lost, then repeated)                           | `reordering_is_detected`                          |
| Loss                              | counter (lost)                                          | `loss_is_detected`                                |
| Unacceptable delay, staleness     | timestamp against the subscriber's `max_latency` (late) | `delay_past_the_age_limit_is_detected` (boundary) |
| Insertion, masquerade             | Data ID (refused)                                       | `masquerade_and_wrong_interface_are_detected`     |
| Addressing error, wrong interface | Data ID (refused)                                       | the same                                          |
| Truncation, malformed payload     | length and CRC-32 (refused)                             | `truncation_is_detected`                          |

A refused frame leaves the counter where it was, so the next intact frame is
also judged, as lost. The delay rows run on the interfaces with an age limit
(section 1). The host image `host_test_safety_gateway` sends companion frames
byte by byte through nano-ros itself: a CRC mismatch, a foreign Data ID, a
repeated counter and a frame just over the age limit are each one
`E2E_VERIFY_FAIL`, good frames and one just under the limit none.

The harness models the frame (counter, stamp, CRC verdict, Data ID), not its
bytes: nano-ros's crates are not on a registry the workspace's `cargo test`
can reach.

## 5. Gaps

| #   | Gap                                                                                                                                          | Effect here                                                                                                                                                                                                                  |
| :-- | :------------------------------------------------------------------------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| G4  | Zenoh only. Cyclone DDS, XRCE-DDS and uORB have no carrier, and an image declaring `safety` on them is refused (nano-ros RFC-0028 section 7) | The WP1 HPC boundary is Cyclone DDS (implementation-conventions.md C3, #22): no E2E there today                                                                                                                              |
| G5  | No CAN FD profile: a fixed-length frame with CRC, counter and Data ID, and a raw FlexCAN helper (nano-ros issue 2573, open)                  | The section 8.3 rows (F4 actuator commands, A13 feedback) are configured here and carried by `I16`                                                                                                                           |
| G7  | The fault sink runs outside every contract path; its verdicts reach `N1` through a bounded queue the analysis does not see (nano-ros #7776)  | `N1`'s P0 time has no certified bound (autoware_si_safety_gateway README)                                                                                                                                                    |
| G8  | A C or C++ publisher sends no companion frame: nros-cpp creates its publisher past the companion table                                       | The section 8.2 rows a C++ node publishes and the island also reads (`I7`'s MRM state, `I16`'s vehicle status) are not protected yet; the C++ test scripts frame their HPC interfaces themselves (`companion_publisher.hpp`) |
| G9  | A polling subscription on a companion topic is refused                                                                                       | `I7` takes the operation mode state and the gear command with callback subscriptions (its README)                                                                                                                            |

G1 (no Data ID) and G2 (a CRC over the payload only) of the RFC-0028 frame
are closed by the companion frame.

## 6. Open questions for the design owner

1. **Q1 as stated does not hold in full.** The companion frame covers every
   section 8.4 row on zenoh; the CAN FD link (G5) and a non-zenoh RMW (G4)
   are not covered.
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
   `late` verdict reads the carrier's publication timestamp, the
   publisher's wall clock against the island's, so it holds only while the
   two clocks agree; the island's time base is valid only while `N12`
   reports it (A3). `N1` hands each `N12` status to the transport
   (`nros::set_time_base_valid`): while `A3` is invalid every frame under an
   age limit is late, reported and never passed. Before `N12`'s first status
   the time base counts as valid.
6. **Vehicle status topic.** Section 8.2 writes
   `/vehicle/status/control_mode_status`; the contracts use Autoware's
   `/vehicle/status/control_mode`, and so does `e2e.yaml`.
