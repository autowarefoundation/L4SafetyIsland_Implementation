# cspell:ignore caselog selftest
"""The link mutator's self-test (link_selftest.sh): talker, listener and the check.

    python3 link_selftest.py talk <talker.jsonl> <count>
    python3 link_selftest.py listen <listener.jsonl>
    python3 link_selftest.py check <dir>

The talker plays the HPC: HpcHeartbeat at 100 Hz, sequence 0..count-1, the send time
(CLOCK_REALTIME) as its stamp; it records each message's fields. The listener plays the
island: it subscribes serialized and records the bytes and the receive time of each
message. The check reads them: a message equal to a sent one is that one; one that cannot
be read, or differs from a sent one in one field, is that one corrupted. It compares the
outcome with link_mutator.jsonl.
"""

import json
import math
import os
import sys
import time

from caselog import read
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from rclpy.serialization import deserialize_message

from autoware_safety_island_msgs.msg import HpcHeartbeat

SOURCE = "/l4si/hpc_link/si/in/heartbeat"
DESTINATION = "/si/in/heartbeat"
LATE_S = 0.1
SIGMAS = 4.0


def fields(msg):
    return [
        msg.stamp.sec,
        msg.stamp.nanosec,
        msg.sequence,
        msg.self_test,
        msg.self_test_fault_code,
    ]


def talk(path, count):
    rclpy.init()
    node = Node("l4si_selftest_hpc")
    pub = node.create_publisher(
        HpcHeartbeat, SOURCE, QoSProfile(depth=10, reliability=ReliabilityPolicy.RELIABLE)
    )
    deadline = time.monotonic() + 30.0
    while pub.get_subscription_count() == 0 and time.monotonic() < deadline:
        rclpy.spin_once(node, timeout_sec=0.1)
    time.sleep(2.0)
    with open(path, "w") as fh:
        for seq in range(count):
            now = time.time()
            msg = HpcHeartbeat(sequence=seq, self_test=HpcHeartbeat.SELF_TEST_PASS)
            msg.stamp.sec = int(now)
            msg.stamp.nanosec = int((now - int(now)) * 1e9)
            pub.publish(msg)
            fh.write(json.dumps({"seq": seq, "tx": now, "fields": fields(msg)}))
            fh.write("\n")
            time.sleep(0.01)
    node.destroy_node()
    rclpy.shutdown()


def listen(path):
    rclpy.init()
    node = Node("l4si_selftest_island")
    fh = open(path, "w", buffering=1)

    def on_data(data):
        fh.write(json.dumps({"rx": time.time(), "hex": bytes(data).hex()}) + "\n")

    node.create_subscription(
        HpcHeartbeat,
        DESTINATION,
        on_data,
        QoSProfile(depth=10, reliability=ReliabilityPolicy.RELIABLE),
        raw=True,
    )
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass


def check(directory):
    sent = read(os.path.join(directory, "talker.jsonl"))
    received = read(os.path.join(directory, "listener.jsonl"))
    mutator = read(os.path.join(directory, "link_mutator.jsonl"))
    config = next(r for r in mutator if r["event"] == "configured")
    actions = {r["index"]: r["action"] for r in mutator if r["event"] == "mutated"}
    by_fields = {tuple(r["fields"]): r for r in sent}
    n = len(sent)
    arrived, corrupted, late, unknown = set(), set(), set(), 0
    for r in received:
        try:
            got = tuple(fields(deserialize_message(bytes.fromhex(r["hex"]), HpcHeartbeat)))
        except Exception:
            got = None
        match = by_fields.get(got)
        if match is None:
            # One flipped byte changes one field: the original is the sent one with the
            # same stamp (unique), or, when the stamp is the field changed, the same sequence.
            candidates = [
                s for s in sent if got and sum(a == b for a, b in zip(s["fields"], got)) >= 4
            ]
            by_stamp = [s for s in candidates if s["fields"][:2] == list(got[:2])]
            candidates = by_stamp or candidates
            if len(candidates) != 1:
                unknown += 1
                continue
            match = candidates[0]
            corrupted.add(match["seq"])
        arrived.add(match["seq"])
        if r["rx"] - match["tx"] > LATE_S:
            late.add(match["seq"])
    seen = {a: sum(1 for v in actions.values() if v == a) for a in ("drop", "corrupt", "delay")}
    failures = []
    for action, count in seen.items():
        share = config[action]
        sd = math.sqrt(n * share * (1 - share))
        if abs(count - n * share) > SIGMAS * sd + 1:
            failures.append(f"{action}: {count} of {n}, configured share {share}")
    for what, observed, action in (
        ("missing", {r["seq"] for r in sent} - arrived, "drop"),
        ("corrupted", corrupted, "corrupt"),
        ("late", late, "delay"),
    ):
        expected = {i for i, a in actions.items() if a == action}
        if observed != expected:
            failures.append(
                f"{what} at the listener: {sorted(observed ^ expected)[:10]} differ from the "
                f"messages the mutator chose to {action}"
            )
    if unknown:
        failures.append(f"{unknown} received messages match no sent one")
    summary = {
        "sent": n,
        "received": len(received),
        "missing": n - len(arrived),
        "corrupted": len(corrupted),
        "late": len(late),
        "mutator": seen,
        "configured": {a: config[a] for a in ("drop", "corrupt", "delay", "delay_ms", "seed")},
        "failures": failures,
    }
    with open(os.path.join(directory, "link_check.json"), "w") as fh:
        json.dump(summary, fh, indent=1)
    print(json.dumps(summary, indent=1))
    return 1 if failures else 0


def main():
    verb = sys.argv[1]
    if verb == "talk":
        talk(sys.argv[2], int(sys.argv[3]))
    elif verb == "listen":
        listen(sys.argv[2])
    elif verb == "check":
        return check(sys.argv[2])
    return 0


if __name__ == "__main__":
    sys.exit(main())
