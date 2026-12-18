# cspell:ignore caselog heapq
"""The link mutator: corrupts, delays and drops a configured share of HPC-link messages.

It relays each configured topic pair `source>destination` as serialized messages (CDR, the
bytes on the wire): the HPC side publishes on the source, the island side reads the
destination. Every message draws once from a seeded generator and is, in turn:

- dropped (share `drop`): never published;
- corrupted (share `corrupt`): one byte of its payload, after the 4-byte CDR header,
  inverted, then published at once; a byte whose inversion leaves the message unchanged
  (alignment padding) is not taken, so every corruption alters what the island reads;
- delayed (share `delay`): published `delay_ms` later (so it can arrive after later ones);
- otherwise published at once, unchanged.

    L4SI_LINK_MUTATION  drop=<share>,corrupt=<share>,delay=<share>,delay_ms=<ms>,seed=<n>
    L4SI_LINK_TOPICS    <source>><destination>[;...]

It waits for a publisher on each source to learn its type. Each mutated message is one
record of link_mutator.jsonl (`mutated`: topic, index, action, for `corrupt` the byte
offset); `counts` records the totals per topic every 5 s and at the end.
"""

import heapq
import os
import random
import sys
import time

from caselog import EventLog
import rclpy
from rclpy.node import Node
from rclpy.qos import QoSProfile
from rclpy.qos import ReliabilityPolicy
from rclpy.serialization import deserialize_message
from rosidl_runtime_py.utilities import get_message

ACTIONS = ("drop", "corrupt", "delay")
CDR_HEADER = 4
CORRUPT_TRIES = 16
COUNTS_EVERY_S = 5.0


def parse_mutation(text):
    config = {"drop": 0.0, "corrupt": 0.0, "delay": 0.0, "delay_ms": 100.0, "seed": 1}
    for item in filter(None, (part.strip() for part in text.split(","))):
        key, _, value = item.partition("=")
        if key not in config:
            raise SystemExit(f"L4SI_LINK_MUTATION: unknown key {key!r} ({', '.join(config)})")
        config[key] = int(value) if key == "seed" else float(value)
    if sum(config[a] for a in ACTIONS) > 1.0:
        raise SystemExit("L4SI_LINK_MUTATION: drop + corrupt + delay is above 1")
    return config


def parse_topics(text):
    pairs = []
    for item in filter(None, (part.strip() for part in text.split(";"))):
        source, _, destination = item.partition(">")
        if not source.startswith("/") or not destination.startswith("/"):
            raise SystemExit(f"L4SI_LINK_TOPICS: {item!r} is not <source>><destination>")
        pairs.append((source, destination))
    if not pairs:
        raise SystemExit("L4SI_LINK_TOPICS names no topic pair")
    return pairs


class Mutator(Node):
    def __init__(self, log, config, pairs):
        super().__init__("l4si_link_mutator")
        self.log = log
        self.config = config
        self.rng = random.Random(config["seed"])
        self.qos = QoSProfile(depth=10, reliability=ReliabilityPolicy.RELIABLE)
        self.pending = list(pairs)
        self.links = {}
        self.counts = {}
        self.delayed = []
        self.order = 0
        self.last_counts = time.monotonic()
        self.create_timer(0.005, self.tick)
        log.write("configured", **config, topics=[f"{s}>{d}" for s, d in pairs])

    def connect(self):
        types = dict(self.get_topic_names_and_types())
        for source, destination in list(self.pending):
            names = types.get(source)
            if not names:
                continue
            typ = get_message(names[0])
            pub = self.create_publisher(typ, destination, self.qos)
            self.create_subscription(
                typ, source, lambda data, s=source: self.on_message(s, data), self.qos, raw=True
            )
            self.links[source] = (destination, pub, typ)
            self.counts[source] = {"received": 0, "passed": 0, **{a: 0 for a in ACTIONS}}
            self.pending.remove((source, destination))
            self.log.write("linked", source=source, destination=destination, type=names[0])

    def on_message(self, source, data):
        destination, pub, typ = self.links[source]
        counts = self.counts[source]
        index = counts["received"]
        counts["received"] += 1
        draw = self.rng.random()
        c = self.config
        if draw < c["drop"]:
            action = "drop"
        elif draw < c["drop"] + c["corrupt"]:
            action = "corrupt"
        elif draw < c["drop"] + c["corrupt"] + c["delay"]:
            action = "delay"
        else:
            counts["passed"] += 1
            pub.publish(data)
            return
        counts[action] += 1
        record = {"topic": source, "index": index, "action": action}
        if action == "corrupt":
            buf, offset = self.corrupt(data, typ)
            record["offset"] = offset
            pub.publish(buf)
        elif action == "delay":
            release = time.monotonic() + c["delay_ms"] / 1000.0
            heapq.heappush(self.delayed, (release, self.order, pub, data))
            self.order += 1
        self.log.write("mutated", **record)

    def corrupt(self, data, typ):
        original = deserialize_message(data, typ)
        for _ in range(CORRUPT_TRIES):
            offset = self.rng.randrange(CDR_HEADER, len(data))
            buf = bytearray(data)
            buf[offset] ^= 0xFF
            try:
                if deserialize_message(bytes(buf), typ) == original:
                    continue
            except Exception:  # an unreadable message is corrupted too
                pass
            return bytes(buf), offset
        return bytes(buf), offset

    def tick(self):
        if self.pending:
            self.connect()
        now = time.monotonic()
        while self.delayed and self.delayed[0][0] <= now:
            _release, _order, pub, data = heapq.heappop(self.delayed)
            pub.publish(data)
        if now - self.last_counts >= COUNTS_EVERY_S:
            self.last_counts = now
            self.log.write("counts", counts=self.counts)


def main():
    log = EventLog("link_mutator")
    config = parse_mutation(os.environ.get("L4SI_LINK_MUTATION", ""))
    pairs = parse_topics(os.environ.get("L4SI_LINK_TOPICS", ""))
    rclpy.init(args=sys.argv)
    node = Mutator(log, config, pairs)
    try:
        rclpy.spin(node)
    except (KeyboardInterrupt, rclpy.executors.ExternalShutdownException):
        pass
    log.write("counts", counts=node.counts, final=True, unlinked=[s for s, _ in node.pending])


if __name__ == "__main__":
    main()
