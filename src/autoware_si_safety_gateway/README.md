# autoware_si_safety_gateway

## Purpose

Island node `N1` `si_safety_gateway` (design V1.0 sections 6.1, 8.1, 8.2 and
8.4, [WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 3):
the only door between the HPC and the island. It verifies every section 8.1
signal (SI-E2E/A or /B and the age limit) before an island node reads it,
passes the section 8.2 signals the island produces to the HPC, and turns every
verification failure into a `FaultEvent` for `N8` (B15), never a silent drop.
A thin adapter over nano-ros's E2E protocol (decision Q1,
[e2e-configuration.md](../../docs/design/e2e-configuration.md)).

## Inner-workings / Algorithms

The logic is `si_nodes::safety_gateway::SafetyGateway`, a pure step function
in `crates/si-nodes`. This package binds it to nano-ros endpoints: every
section 8.1 row is a validated subscription (`features = ["safety"]` in the
bringup's `system.toml`), whose callback hands the step function nano-ros's
verdict on the frame and whether its payload decodes. A forwarded frame is
published unchanged (its CDR bytes) on its `/si/verified/` topic.

| Check, in this order | Rejected as    | Section 8.4 threat                                      |
| :------------------- | :------------- | :------------------------------------------------------ |
| No verdict, no CRC   | unchecked      | nothing was verified                                    |
| CRC mismatch         | corrupted      | corruption; truncation in transit                       |
| Does not decode (1)  | malformed      | truncation, malformed payload                           |
| Duplicate            | repeated       | unintended repetition; reordering                       |
| Gap                  | lost           | loss; reordering                                        |
| Time base invalid    | age not judged | (`N12` invalid: the age check is reported invalid)      |
| Late                 | late           | unacceptable delay, staleness (the row's `max_latency`) |

(1) Every row but the trajectory and the object list (known limits).

Each rejection publishes one `E2E_VERIFY_FAIL` and logs the row and the reason;
the frame is not forwarded. A frame from a new publisher (`publisher_changed`)
is not a failure: nano-ros starts the sequence again from it.

The age limit of a row is the `max_latency` of its subscription in the node's
contract; nano-ros judges it (the receiver's wall clock against the
publisher's stamp). That age holds only while the two clocks agree, so it is
trusted only while `N12` reports the time base valid (A3): until the first
status, and while it is invalid, every frame that passes the other checks is
rejected with the age check reported invalid. A status that does not decode
counts as invalid. The `TIME_BASE_INVALID` an `N12` status carries is relayed
to `N8` on each status that carries it (`N1` is the code's reporter).

The island state (`N3`) and the island sensor health (`N17`) are published
unchanged on their section 8.2 topics; nano-ros adds the CRC and counter on the
way out. The other section 8.2 rows come with their producers.

## Inputs / Outputs

### Input

| Name                                     | Type                                                 | Description                       |
| :--------------------------------------- | :--------------------------------------------------- | :-------------------------------- |
| `/si/in/heartbeat`                       | `autoware_safety_island_msgs/msg/HpcHeartbeat`       | Section 8.1, validated            |
| `/si/in/capability`                      | `autoware_safety_island_msgs/msg/HpcCapability`      | Section 8.1, validated            |
| `/si/in/odd_status`                      | `autoware_safety_island_msgs/msg/OddStatus`          | Section 8.1, validated            |
| `/localization/kinematic_state`          | `nav_msgs/msg/Odometry`                              | Section 8.1, validated            |
| `/localization/acceleration`             | `geometry_msgs/msg/AccelWithCovarianceStamped`       | Section 8.1, validated            |
| `/control/command/gear_cmd`              | `autoware_vehicle_msgs/msg/GearCommand`              | Section 8.1, validated            |
| `/control/command/turn_indicators_cmd`   | `autoware_vehicle_msgs/msg/TurnIndicatorsCommand`    | Section 8.1, validated            |
| `/control/command/hazard_lights_cmd`     | `autoware_vehicle_msgs/msg/HazardLightsCommand`      | Section 8.1, validated            |
| `/planning/scenario_planning/trajectory` | `autoware_planning_msgs/msg/Trajectory`              | Section 8.1, validated            |
| `/si/in/corridor`                        | `autoware_safety_island_msgs/msg/SafetyCorridor`     | Section 8.1, validated            |
| `/api/operation_mode/state`              | `autoware_adapi_v1_msgs/msg/OperationModeState`      | Section 8.1, validated            |
| `/si/in/refuge`                          | `autoware_safety_island_msgs/msg/PullOverRefuge`     | Section 8.1, validated            |
| `/perception/object_recognition/objects` | `autoware_perception_msgs/msg/PredictedObjects`      | Section 8.1 (optional), validated |
| `/si/internal/time_base`                 | `autoware_safety_island_msgs/msg/TimeBaseStatus`     | `N12`'s time-base status (A3)     |
| `/si/internal/island_state`              | `autoware_safety_island_msgs/msg/IslandState`        | `N3`'s island state, for egress   |
| `/si/internal/sensor_health`             | `autoware_safety_island_msgs/msg/IslandSensorHealth` | `N17`'s sensor health, for egress |

### Output

| Name                       | Type                                                 | Description                                                     |
| :------------------------- | :--------------------------------------------------- | :-------------------------------------------------------------- |
| `/si/verified/<row>`       | the row's type                                       | Each section 8.1 row once verified (B1-B13)                     |
| `/si/internal/fault_event` | `autoware_safety_island_msgs/msg/FaultEvent`         | `E2E_VERIFY_FAIL` per rejected frame, `TIME_BASE_INVALID` (B15) |
| `/si/out/state`            | `autoware_safety_island_msgs/msg/IslandState`        | Section 8.2, to the HPC (F7)                                    |
| `/si/out/sensor_health`    | `autoware_safety_island_msgs/msg/IslandSensorHealth` | Section 8.2, to the HPC (F7)                                    |

The rates and age limits are in the node's contract,
[si_safety_gateway.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_safety_gateway.contract.yaml);
the profile and Data ID of each row in the bringup's
[config/e2e.yaml](../autoware_safety_island_bringup/config/e2e.yaml).

## Parameters

None.

## Assumptions / Known limits

- **Masquerade and wrong interface are not detected.** They need a Data ID on
  the wire; nano-ros carries none (e2e-configuration.md, gap G1). A foreign
  frame with a valid counter, stamp and CRC is forwarded; the host tests state
  this as a test.
- **A publisher without nano-ros's E2E is rejected.** A frame that reaches
  the subscription without a CRC is unchecked, so it is rejected with an
  event. Stock Autoware publishing over its own RMW sends none.
- **A time-base status that stops arriving is not detected here.** The last
  status holds until the next one.
- **Not in the deployment images yet.** With `N1` in `system.launch.xml`
  the census of the cross images stops: its native census image sizes the
  executor for 8 contract age monitors while the contract has 15 (nano-ros
  gap). The host image `host_test_safety_gateway` runs this node.
- **Silence is not detected here.** A row that stops is `N2`'s to detect.
- **The trajectory and the object list are not decoded.** Their `.msg`
  files state no bound, so the generated types hold a default capacity (64
  elements a sequence): too few for the design's 250 trajectory points, and
  megabytes of stack for the nested object list. Their CRC covers truncation
  in transit; a payload malformed at the sender is not caught here. Bounding
  them (`nros-codegen.toml`) comes with their consumers.
- **The object list has no wire bound either.** nano-ros drops a sample larger
  than its receive buffer inside the transport, before `N1` sees it.

## Build and test

```bash
cargo test -p si-nodes safety_gateway                  # the step function
cargo test -p si-platform-host --test safety_gateway   # section 8.4 threat table per row, age boundary, N12 invalid
nros run autoware_safety_island_bringup:host_test_safety_gateway --expect "safety_gateway_script: PASS"
```
