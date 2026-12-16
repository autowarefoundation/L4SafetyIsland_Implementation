# autoware_si_time_quality_monitor

## Purpose

Island node `N12` `si_time_quality_monitor` (design V1.0 section 6.1,
[WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 3): watches
the gPTP time base (A2) and declares it valid or invalid to `N1`
`si_safety_gateway` (A3, 1 Hz). A lost or degraded time base invalidates every
age check `N1` makes.

## Inner-workings / Algorithms

The logic is `si_nodes::time_quality_monitor::TimeQualityMonitor`, a pure step
function in `crates/si-nodes`. This package binds it to nano-ros endpoints:
the subscription folds every sync report since the previous step (all
synchronised or not, the largest offset, the newest arrival), and the 1 Hz
timer steps the logic and publishes the status.

| Verdict                       | When                                                                                                                           |
| :---------------------------- | :----------------------------------------------------------------------------------------------------------------------------- |
| valid                         | A report within `sync_timeout_ms`, and every report since the previous step synchronised with an offset within `max_offset_ns` |
| invalid `NO_REPORT`           | No report within `sync_timeout_ms`, or none since boot                                                                         |
| invalid `NOT_SYNCHRONIZED`    | A report since the previous step said the port is not synchronised                                                             |
| invalid `OFFSET_OUT_OF_BOUND` | A report since the previous step had an offset beyond `max_offset_ns`                                                          |

The reasons are checked in that order. One bad report between two steps is
enough, even when the newest is good again. Lock is enough to be valid: there
is no qualification window.

`TIME_BASE_INVALID` is the status's `fault_code` while the time base is
invalid after it was valid once; a time base still locking at boot is not a
fault. The node does not publish to `N8` itself: the code's reporter is `N1`
(B15, `si_core::FaultCode::reporter`), which reads it from the status.
Carried as a level, the code survives a lost status message.

## Inputs / Outputs

### Input

| Name                           | Type                                            | Description                                          |
| :----------------------------- | :---------------------------------------------- | :--------------------------------------------------- |
| `/si/platform/gptp_sync_state` | `autoware_safety_island_msgs/msg/GptpSyncState` | The gPTP port's sync state and offset (A2), per sync |

### Output

| Name                     | Type                                             | Description                                                     |
| :----------------------- | :----------------------------------------------- | :-------------------------------------------------------------- |
| `/si/internal/time_base` | `autoware_safety_island_msgs/msg/TimeBaseStatus` | Valid or invalid, the reason and `TIME_BASE_INVALID` (A3), 1 Hz |

The status is stamped with ROS time; arrivals of the sync state are taken on
the island's monotonic clock. The rate is in the node's contract,
[si_time_quality_monitor.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_time_quality_monitor.contract.yaml).

## Parameters

Declared once in [schema/si_time_quality_monitor.schema.json](schema/si_time_quality_monitor.schema.json),
defaults in [config/si_time_quality_monitor.param.yaml](config/si_time_quality_monitor.param.yaml);
the bringup's branch files set them (`config/<branch>/si_time_quality_monitor.param.yaml`).

| Name              | Type    | Description                                                            |
| :---------------- | :------ | :--------------------------------------------------------------------- |
| `max_offset_ns`   | integer | Largest offset from the grandmaster, either sign, of a valid time base |
| `sync_timeout_ms` | integer | Silence of the sync reports that counts as a lost sync                 |

Both values are PROVISIONAL (the schema says why). A missing or invalid
parameter leaves the node without a configuration: the time base is then
never valid, and the node logs an error.

## Assumptions / Known limits

- **A2 is a topic, PROVISIONAL.** 802.1AS is not a ROS topic, and nano-ros
  has no API for the platform's sync state. The platform's gPTP stack (WP1,
  hardware track) is to publish its port state on
  `/si/platform/gptp_sync_state`; the host tests script it.
- **Not in the deployment images.** The pinned nano-ros
  (nightly-2026-12-12) stops its entity census of a cross image at four
  nodes (nano-ros #6518). The host image `host_test_time_quality` runs this
  node.
- **No consumer yet.** `N1` (#25) reads the status and reports
  `TIME_BASE_INVALID` to `N8`; `N2` passes no stamps until the time base is
  valid (its README).

## Build and test

```bash
cargo test -p si-nodes time_quality_monitor            # the step function
cargo test -p si-platform-host --test time_quality     # scripted gPTP stack, relayed to N8
nros run autoware_safety_island_bringup:host_test_time_quality --expect "time_quality_script: PASS"
```
