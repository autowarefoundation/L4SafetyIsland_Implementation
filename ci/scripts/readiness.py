#!/usr/bin/env python3
# cspell:ignore scensim
"""How long each readiness step inside the runs took, against its limit.

    readiness.py <stack dir> <agent.yaml> <pilot timeout s>

Reads the scensim stack's record (events.jsonl) and its ego's logs (the vehicle agent,
Autoware's pose_initializer): each pilot start until ready, each map switch, each reset
of the ego until localized, each NDT align. A step that took 75 % of its limit or more is
marked NEAR LIMIT, so that slow hosts show before they fail. Prints one line per step.
"""

import json
from pathlib import Path
import re
import sys

# scensim's agent relay bounds a whole reset (scenario_agent_relay, reset_timeout).
RESET_LIMIT = 120.0
ALIGN_WAIT_DEFAULT = 60.0
NEAR = 0.75
LINE = re.compile(r"^\[(\w+)\] \[(\d+\.\d+)\] \[([^\]]+)\]: (.*)$")


def mark(seconds, limit):
    flag = "  NEAR LIMIT" if limit and seconds >= NEAR * limit else ""
    return f"{seconds:.1f} s [limit {limit:.0f} s]{flag}"


def log_lines(path):
    try:
        text = path.read_text(errors="replace")
    except OSError:
        return []
    out = []
    for line in text.splitlines():
        m = LINE.match(line)
        if m:
            out.append((float(m.group(2)), m.group(4)))
    return out


def align_wait(agent_yaml):
    try:
        for line in Path(agent_yaml).read_text().splitlines():
            m = re.match(r"^align_wait:\s*([0-9.]+)", line)
            if m:
                return float(m.group(1))
    except OSError:
        pass
    return ALIGN_WAIT_DEFAULT


def events(stack, pilot_limit):
    lines = []
    starts = {}
    try:
        records = [json.loads(x) for x in (stack / "events.jsonl").read_text().splitlines()]
    except (OSError, ValueError):
        return lines
    t0 = records[0]["t_wall"] if records else 0.0
    for e in records:
        name, t = e.get("event"), e.get("t_wall", 0.0)
        if name == "world.ready":
            lines.append(f"stack: the bridge serves SSv2 {t - t0:.1f} s after the stack start")
        elif name == "map.preload":
            took = e.get("seconds")
            took = f" in {took} s" if took is not None else ""
            said = e.get("message") or e.get("error") or ""
            lines.append(f"map switch to {e.get('map')}: town {e.get('state')}{took} ({said})")
        elif name == "pilot.start":
            starts[e.get("entity")] = t
        elif name == "pilot.ready" and e.get("entity") in starts:
            took = t - starts.pop(e["entity"])
            lines.append(f"pilot {e['entity']}: ready {mark(took, pilot_limit)}")
        elif name == "pilot.exit":
            starts.pop(e.get("entity"), None)
            lines.append(f"pilot {e.get('entity')}: exited (code {e.get('code')})")
    for entity in starts:
        lines.append(f"pilot {entity}: started, never ready")
    return lines


def resets(agent_logs, wait):
    lines = []
    for log in agent_logs:
        start, waited = None, ""
        for t, text in log_lines(log):
            if text == "command reset":
                start, waited = t, ""
            elif start is not None and text.startswith("an initialization the agent did not start"):
                waited = f" (waited for Autoware's own initialization, align_wait {wait:.0f} s)"
            elif start is not None and text.startswith("localized after"):
                lines.append(f"ego reset: localized {mark(t - start, RESET_LIMIT)}{waited}")
                start = None
            elif start is not None and text.startswith("command reset -> FAILED"):
                why = text.split(": ", 1)[-1]
                lines.append(f"ego reset: FAILED after {t - start:.1f} s: {why}")
                start = None
        if start is not None:
            lines.append("ego reset: did not end")
    return lines


def aligns(initializer_logs, wait):
    lines = []
    for log in initializer_logs:
        start = None
        for t, text in log_lines(log):
            if text.startswith("Call align server"):
                start = t
            elif start is not None and text.startswith("align server succeeded"):
                lines.append(f"ego NDT align: {mark(t - start, wait)}")
                start = None
        if start is not None:
            lines.append("ego NDT align: did not end")
    return lines


def main(argv):
    stack, agent_yaml, pilot_limit = Path(argv[1]), argv[2], float(argv[3])
    wait = align_wait(agent_yaml)
    pilot = sorted(
        d / "node"
        for d in (stack / "proc" / "pilot-ego").glob("*")
        if d.is_dir() and not d.is_symlink()
    )
    out = events(stack, pilot_limit)
    out += resets([d / "vehicle_agent" / "err" for d in pilot], wait)
    out += aligns([d / "autoware_pose_initializer_node-1" / "err" for d in pilot], wait)
    for line in out:
        print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
