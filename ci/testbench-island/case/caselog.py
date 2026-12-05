# cspell:ignore caselog gettime
"""One JSON object per line: what each case process did, with both clocks.

Every record has `t_wall` (time.time(), s) and `t_mono` (CLOCK_MONOTONIC, s), so records of
processes on one host line up, and `event`. The judges read these files (README.md).
"""

import json
import os
import time


def now():
    return {"t_wall": time.time(), "t_mono": time.clock_gettime(time.CLOCK_MONOTONIC)}


class EventLog:
    def __init__(self, name):
        directory = os.environ.get("SCENSIM_ATTACHMENT_DIR") or os.getcwd()
        os.makedirs(directory, exist_ok=True)
        self.path = os.path.join(directory, f"{name}.jsonl")
        self.fh = open(self.path, "a", buffering=1)
        self.name = name

    def write(self, event, **fields):
        record = {**now(), "source": self.name, "event": event, **fields}
        self.fh.write(json.dumps(record, sort_keys=True) + "\n")
        return record


def read(path):
    out = []
    try:
        with open(path) as fh:
            for line in fh:
                line = line.strip()
                if line:
                    out.append(json.loads(line))
    except FileNotFoundError:
        pass
    return out
