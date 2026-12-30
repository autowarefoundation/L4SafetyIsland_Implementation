# autoware_si_safety_gateway

## Purpose

Island node `N1` `si_safety_gateway` (design V1.0 sections 6.1, 8.1, 8.2 and
8.4, [WP0-WP3-SafetyFloor.md](../../docs/WP0-WP3-SafetyFloor.md) section 3):
the reporter of the island's E2E verdicts. Every frame of the HPC link that
fails its check becomes an `E2E_VERIFY_FAIL` `FaultEvent` for `N8` (B15),
never a silent drop. A thin adapter over nano-ros's E2E (decision Q1,
[e2e-configuration.md](../../docs/design/e2e-configuration.md)).

`N1` forwards nothing. The island's consumers subscribe the section 8.1
topics themselves, each with `e2e: required` and the section's age limit
(`max_latency`) on its own contract row, and the producers of the section
8.2 signals publish them themselves. nano-ros checks every frame in the
transport against the topic's Data ID
([interfaces.contract.yaml](../autoware_safety_island_bringup/launch/interfaces.contract.yaml)),
its CRC, length and counter, and the subscriber's age limit; the frames
travel as SI-E2E companion frames (the `companion` carrier of each image's
platform file).

## Inner-workings / Algorithms

The logic is `si_nodes::safety_gateway::SafetyGateway`, a pure step function
in `crates/si-nodes`. This package binds it to nano-ros:

1. **The sink.** `register` installs the image's E2E fault sink
   (`nros::companion::set_fault_hook`) before it creates anything. nano-ros
   calls it on the receive path of every companion subscription of the image,
   inside the subscription's take, for every frame that is refused (short
   header, length mismatch, CRC mismatch, wrong Data ID) or delivered with a
   verdict that is not valid (frames lost before it, repeated or reordered,
   late against the subscriber's `max_latency`, a new publisher). The sink
   copies the verdict (Data ID, kind, the subscription's counts; no topic
   string) into a static 32-slot `heapless::mpmc::MpMcQueue`, or, when the
   queue is full, drops it and adds one to an atomic drop counter.
2. **The drain.** The contract's `drain` path, a 100 Hz timer (the P0
   period), takes up to 32 verdicts from the queue and the drop counter and
   steps the logic, which raises one `E2E_VERIFY_FAIL` per verdict and one
   more when the drop counter moved since the previous drain. The publisher
   on `/si/internal/fault_event` is created in `register`, never from the
   sink.
3. **The time base.** `N12`'s status (A3) is read by the drain, which hands
   it to the transport (`nros::set_time_base_valid`): while it is invalid,
   every age is unknown, so a frame under an age limit is late, reported and
   never passed. The `TIME_BASE_INVALID` it carries is relayed to `N8` (`N1`
   is that code's reporter), whose reaction table degrades on it.

| Transport verdict            | Section 8.4 threat                                  |
| :--------------------------- | :-------------------------------------------------- |
| Refused: CRC mismatch        | corruption                                          |
| Refused: length, short frame | truncation                                          |
| Refused: wrong Data ID       | insertion, masquerade, wrong interface (addressing) |
| Judged: repeated             | unintended repetition, reordering                   |
| Judged: lost                 | loss, reordering                                    |
| Judged: late                 | unacceptable delay (the subscriber's `max_latency`) |
| Judged: new publisher        | a sender restarted or replaced                      |

A plain subscription (every consumer's) is never handed a repeated or late
message: nano-ros withholds it and reports it as above. A plain subscription
on a topic its subscriber requires (`e2e: required`) stands only if the
image's sink is installed when it is created; so every image with such a
consumer includes `N1`, right after `interfaces.launch.xml` and before any
consumer.

### The sink's cost

The sink does one copy of a verdict of at most 32 bytes (a test in
`crates/si-nodes` asserts the bound; 28 bytes on x86-64) and one enqueue of
Vyukov's bounded queue: a fixed number of atomic loads and stores and one
compare-and-swap, retried only when another producer preempts it within the
enqueue, so at most once per executor that can preempt it; or, with the queue
full, one atomic add. No heap, no lock, no I/O, no call that blocks.

This bound is stated, not analysed: the sink runs inside the subscriptions of
other nodes and the verdicts arrive at the rate of the faults, outside any
contract path. The drain is a declared path with a period, but its input
does not enter the response-time analysis. **`N1`'s core in P0 has no
certified bound** until nano-ros #7776 (a contract path triggered by
`e2e_verdict`) replaces the queue with a declared path input.

## Inputs / Outputs

### Input

| Name                     | Type                                             | Description                                               |
| :----------------------- | :----------------------------------------------- | :-------------------------------------------------------- |
| the image's E2E verdicts | nano-ros's E2E fault sink                        | Every frame of a companion subscription that is not valid |
| `/si/internal/time_base` | `autoware_safety_island_msgs/msg/TimeBaseStatus` | `N12`'s time-base status (A3), 1 Hz                       |

### Output

| Name                       | Type                                         | Description                                                                                          |
| :------------------------- | :------------------------------------------- | :--------------------------------------------------------------------------------------------------- |
| `/si/internal/fault_event` | `autoware_safety_island_msgs/msg/FaultEvent` | `E2E_VERIFY_FAIL` per verdict and per drain with dropped verdicts, `TIME_BASE_INVALID` relayed (B15) |

The drain's rate is in the node's contract,
[si_safety_gateway.contract.yaml](../autoware_safety_island_bringup/launch/nodes/si_safety_gateway.contract.yaml);
the Data IDs in
[interfaces.contract.yaml](../autoware_safety_island_bringup/launch/interfaces.contract.yaml);
the age limits on the consumers' rows; the profiles in the bringup's
[config/e2e.yaml](../autoware_safety_island_bringup/config/e2e.yaml).

## Parameters

None.

## Assumptions / Known limits

- **No certified bound** for the sink and the drain's input (above), until
  nano-ros #7776.
- **Registration order.** The sink must be installed before a consumer's
  subscription on a required topic is created, so `N1` is registered first:
  the launch files include it right after `interfaces.launch.xml`, and the
  image entry nano-ros generates constructs the nodes in launch order.
- **A dropped verdict is reported, not described.** A drain whose drop
  counter moved raises one `E2E_VERIFY_FAIL` and logs how many; which
  interfaces they were is lost.
- **The time base is valid until `N12` says otherwise.** nano-ros starts
  with the time base valid, and `N1` changes it only on a status, so an image
  without `N12` (every deployment image today) judges ages on the island's
  clock as it reads.
- **A time-base status that stops arriving is not detected here.** The last
  status holds until the next one.
- **Silence is not detected here.** A row that stops is its consumer's to
  detect (`N2` for the heartbeat).
- **One event per verdict.** A sustained fault on one interface raises an
  event per frame, up to 34 a drain; `N8` records `E2E_VERIFY_FAIL` once per
  drive cycle.

## Build and test

```bash
cargo test -p si-nodes safety_gateway                  # the step function
cargo test -p si-platform-host --test safety_gateway   # section 8.4 threat table per interface to one event each
nros run autoware_safety_island_bringup:host_test_safety_gateway --expect "safety_gateway_script: PASS"
```
