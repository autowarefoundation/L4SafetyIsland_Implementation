# cspell:ignore caselog standin vmax
"""The fault cases' judges: programs over a finished run directory (scensim `judges:`).

    python3 judges.py <judge> <run_dir>

Each prints one JSON object (`verdict` passed or failed, `message`) for scensim, which
records it in judges/<judge>.json beside the scenario's verdict, and writes its full
findings to attachments/case/judge-<judge>.json. `timing` also writes
attachments/case/timeline.json, the run page's timeline. README.md describes the inputs
and every judge.

expectation, outcome, latch and timing judge a run whose scenario injected a fault (the
injector's `trigger` record); in another run they pass as not applicable. gate judges
every run.
"""

import glob
import json
import math
import os
import sys

from caselog import read

FAULT_CODE_HPC_LIVENESS_LOST = 1
SEVERITY_HPC_LOST = 2
MRM_MODES = {6, 7, 8, 9, 10}
# MrmState MRM_OPERATING, MRM_SUCCEEDED, MRM_FAILED (I7's, under Autoware's topic name)
MRM_STATES = {2, 3, 4}
ADS_ACTIVE = 3
STOP_V = 0.1
STOP_HOLD_S = 1.0
LANE_TOLERANCE_M = 0.75
LATCH_MOVE_M = 0.5
GATE_MOVE_M = 0.5
BRIDGE_TIMEOUT_S = 1.0
# RFC section 9.2's budgets: recorded beside the measured spans, never judged here (a
# host or emulated island measures no timing; docs/testing.md).
BUDGET_MS = {"detect": 30.0, "decide": 20.0, "command": 20.0}


class Run:
    def __init__(self, run_dir):
        self.dir = run_dir
        self.att = os.path.join(run_dir, "attachments", "case")
        self.injector = read(os.path.join(self.att, "injector.jsonl"))
        self.gate = read(os.path.join(self.att, "vehicle_gate.jsonl"))
        self.standin = read(os.path.join(self.att, "command_standin.jsonl"))
        self.availability = read(os.path.join(self.att, "availability_standin.jsonl"))
        self.result = self._json(os.path.join(run_dir, "result.json")) or {}
        self.tier = self._text("tier") or "unknown"
        self.graph = self._json(os.path.join(self.att, "island_graph.json")) or {}
        self._bag = None
        self._trace = None

    def _text(self, name):
        try:
            with open(os.path.join(self.att, name)) as fh:
                return fh.read().strip()
        except OSError:
            return None

    @staticmethod
    def _json(path):
        try:
            with open(path) as fh:
                return json.load(fh)
        except (OSError, ValueError):
            return None

    def event(self, records, name):
        for r in records:
            if r.get("event") == name:
                return r
        return None

    def event_after(self, records, name, t):
        for r in records:
            if r.get("event") == name and r["t_wall"] >= t:
                return r
        return None

    @property
    def t0(self):
        r = self.event(self.injector, "frozen")
        return r["t_wall"] if r else None

    @property
    def thaw(self):
        r = self.event(self.injector, "thawed")
        return r["t_wall"] if r else None

    @property
    def faulted(self):
        return self.event(self.injector, "trigger") is not None

    @property
    def standin_active(self):
        return self.event(self.standin, "forwarding") is not None

    def publishers(self, topic):
        return (self.graph.get("publishers") or {}).get(topic, [])

    @property
    def bag(self):
        """The HPC-side rosbag: per topic, (receive time in s, message) pairs."""
        if self._bag is None:
            self._bag = read_bag(os.path.join(self.att, "bag"))
        return self._bag

    @property
    def trace(self):
        """The ego per simulator frame (the gap trace): (t_wall_s, x, y, yaw, speed)."""
        if self._trace is None:
            self._trace = read_trace(self.dir)
        return self._trace

    def contacts(self):
        out = []
        for path in glob.glob(os.path.join(self.dir, "contacts", "*.json")):
            data = self._json(path) or {}
            out += data.get("contacts") or []
        return out


def read_bag(path):
    out = {}
    if not os.path.isdir(path):
        return out
    from rclpy.serialization import deserialize_message
    import rosbag2_py
    from rosidl_runtime_py.utilities import get_message

    reader = rosbag2_py.SequentialReader()
    storage = "mcap" if glob.glob(os.path.join(path, "*.mcap")) else "sqlite3"
    reader.open(
        rosbag2_py.StorageOptions(uri=path, storage_id=storage),
        rosbag2_py.ConverterOptions("cdr", "cdr"),
    )
    types = {}
    for meta in reader.get_all_topics_and_types():
        try:
            types[meta.name] = get_message(meta.type)
        except (AttributeError, ModuleNotFoundError, ValueError):
            types[meta.name] = None
    while reader.has_next():
        topic, data, t_ns = reader.read_next()
        typ = types.get(topic)
        if typ is None:
            continue
        out.setdefault(topic, []).append((t_ns * 1e-9, deserialize_message(data, typ)))
    return out


def read_trace(run_dir):
    out = []
    for path in sorted(glob.glob(os.path.join(run_dir, "gap_trace", "*.jsonl"))):
        start = None
        with open(path) as fh:
            for line in fh:
                rec = json.loads(line)
                if rec.get("type") == "episode":
                    start = rec.get("start_unix")
                    continue
                if rec.get("type") != "frame" or start is None:
                    continue
                ego = (rec.get("entities") or {}).get("ego")
                if not ego or "sim_pose" not in ego:
                    continue
                pose = ego["sim_pose"]
                v = ego.get("velocity") or [0.0, 0.0, 0.0]
                speed = math.hypot(v[0], v[1])
                out.append((start + rec["wall_ns"] * 1e-9, pose[0], pose[1], pose[5], speed))
    return out


def first_after(samples, t, pred=lambda m: True):
    for ts, msg in samples:
        if ts >= t and pred(msg):
            return ts, msg
    return None


def hpc_loss_event(run):
    t0 = run.t0
    if t0 is None:
        return None
    return first_after(
        run.bag.get("/si/internal/fault_event", []),
        t0,
        lambda m: m.code == FAULT_CODE_HPC_LIVENESS_LOST or m.severity >= SEVERITY_HPC_LOST,
    )


def not_injected(run):
    r = run.event(run.injector, "freeze_failed")
    why = r.get("reason") if r else "no `frozen` record in injector.jsonl"
    trig = run.event(run.injector, "trigger")
    if trig is None:
        why += "; the scenario's trigger never reached the injector"
    return f"the fault was not injected: {why}"


def standstill_after(trace, t):
    since = None
    for ts, _x, _y, _yaw, speed in trace:
        if ts < t:
            continue
        if speed < STOP_V:
            since = ts if since is None else since
            if ts - since >= STOP_HOLD_S:
                return since
        else:
            since = None
    return None


def pose_at(trace, t):
    best = None
    for sample in trace:
        if sample[0] <= t:
            best = sample
        else:
            break
    return best


# --- the judges ---------------------------------------------------------------------------


def not_applicable(run):
    return "passed", "not applicable: this scenario injects no fault", {"applicable": False}


def first_mode(run, t0):
    modes = [
        first_after(run.bag.get("/si/internal/island_mode", []), t0, lambda m: m.mode in MRM_MODES),
        first_after(
            run.bag.get("/system/fail_safe/mrm_state", []), t0, lambda m: m.state in MRM_STATES
        ),
    ]
    return min((m for m in modes if m), default=None, key=lambda m: m[0])


# The island's expected reaction to HPC loss, link by link (design V1.0 sections 6.1, 9.2;
# WP0-WP3-SafetyFloor.md section 1.2): N2 declares it, N8 decides HPC_LOST, N3 enters an
# MRM mode, I7 operates the MRM. (link, topic, node, predicate)
EXPECTED_CHAIN = [
    (
        "N2 FaultEvent HPC_LIVENESS_LOST",
        "/si/internal/fault_event",
        "si_hpc_supervisor (N2)",
        lambda m: m.code == FAULT_CODE_HPC_LIVENESS_LOST,
    ),
    (
        "N8 FaultVerdict HPC_LOST",
        "/si/internal/fault_verdict",
        "si_fault_manager (N8)",
        lambda m: m.severity >= SEVERITY_HPC_LOST,
    ),
    (
        "N3 IslandMode MRM",
        "/si/internal/island_mode",
        "si_state_machine (N3)",
        lambda m: m.mode in MRM_MODES,
    ),
    (
        "I7 MrmState MRM_OPERATING",
        "/system/fail_safe/mrm_state",
        "mrm_handler (I7)",
        lambda m: m.state in MRM_STATES,
    ),
]


def judge_expectation(run):
    if not run.faulted:
        return not_applicable(run)
    if run.t0 is None:
        return "failed", not_injected(run), {}
    steps = []
    for link, topic, node, pred in EXPECTED_CHAIN:
        found = first_after(run.bag.get(topic, []), run.t0, pred)
        pubs = run.publishers(topic)
        if found:
            steps.append({"link": link, "status": "seen", "after_t0_ms": (found[0] - run.t0) * 1e3})
        elif not pubs:
            steps.append(
                {
                    "link": link,
                    "status": "not available",
                    "why": f"no island node publishes {topic} ({node} is not in the image)",
                }
            )
        else:
            steps.append({"link": link, "status": "missing", "publishers": pubs})
    ok = all(s["status"] == "seen" for s in steps)
    text = "; ".join(
        f"{s['link']}: {s['status']}"
        + (f" {s['after_t0_ms']:.0f} ms after t0" if s["status"] == "seen" else "")
        for s in steps
    )
    if ok:
        return "passed", f"the island reacted as expected: {text}", {"steps": steps}
    return (
        "failed",
        f"the island's reaction differs from the expected one: {text}",
        {"steps": steps},
    )


def judge_outcome(run):
    if not run.faulted:
        return not_applicable(run)
    if run.t0 is None:
        return "failed", not_injected(run), {}
    trace = run.trace
    if not trace:
        return "failed", "no gap trace: the simulator's record of the ego is missing", {}
    t0 = run.t0
    at_t0 = pose_at(trace, t0)
    stop = standstill_after(trace, t0)
    contacts = run.contacts()
    details = {"contacts": len(contacts)}
    if at_t0:
        details["speed_at_t0"] = at_t0[4]
    if stop is None:
        return "failed", "the ego did not come to a standstill after t0", details
    _ts, x, y, yaw, _v = pose_at(trace, stop)
    dev = abs(y - at_t0[2]) if at_t0 else float("nan")
    yaw_err = abs(math.atan2(math.sin(yaw - at_t0[3]), math.cos(yaw - at_t0[3]))) if at_t0 else 0
    details.update(
        {
            "stop_s": stop - t0,
            "stop_distance_m": math.hypot(x - at_t0[1], y - at_t0[2]) if at_t0 else None,
            "lateral_offset_m": dev,
            "heading_change_rad": yaw_err,
            "stop_pose": [x, y, yaw],
        }
    )
    cause, details["island_stop"] = stop_cause(run, t0, stop)
    details["cause"] = cause
    if contacts:
        return "failed", f"contact during the run ({len(contacts)}); {cause}", details
    if not dev <= LANE_TOLERANCE_M:
        return "failed", f"stopped {dev:.2f} m off the lane's line at t0; {cause}", details
    if not details["island_stop"]:
        return (
            "failed",
            f"stopped {details['stop_s']:.1f} s and {details['stop_distance_m']:.1f} m after t0, "
            f"{dev:.2f} m off the lane's line, no contact, but not by the island: {cause}",
            details,
        )
    return (
        "passed",
        f"stopped {details['stop_s']:.1f} s and {details['stop_distance_m']:.1f} m after t0, "
        f"{dev:.2f} m off the lane's line, no contact; {cause}",
        details,
    )


def stop_cause(run, t0, stop):
    """(why the ego stopped, whether the island's commands did it)."""
    cmds = [ts for ts, _ in run.bag.get("/vehicle/arbiter/control_cmd", []) if t0 <= ts <= stop]
    gaps = [b - a for a, b in zip([t0] + cmds, cmds + [stop])]
    if max(gaps, default=stop - t0) > BRIDGE_TIMEOUT_S:
        return (
            "stopped by the CARLA bridge's command timeout (no vehicle command for "
            f"{max(gaps, default=stop - t0):.1f} s), not by an island command",
            False,
        )
    return "stopped under island commands (/si/command/control_cmd through the gate)", True


def judge_latch(run):
    if not run.faulted:
        return not_applicable(run)
    if run.t0 is None:
        return "failed", not_injected(run), {}
    if run.thaw is None:
        return "failed", "the HPC was never thawed (no `thawed` record)", {}
    after = [s for s in run.trace if s[0] >= run.thaw]
    if not after:
        return "failed", "no gap trace after the thaw", {}
    x0, y0 = after[0][1], after[0][2]
    moved = max(math.hypot(s[1] - x0, s[2] - y0) for s in after)
    vmax = max(s[4] for s in after)
    details = {
        "watched_s": after[-1][0] - run.thaw,
        "moved_m": moved,
        "max_speed": vmax,
        "thaw_reason": run.event(run.injector, "thawed").get("reason"),
    }
    held = moved < LATCH_MOVE_M and vmax < STOP_V
    car = (
        f"the ego {'stayed' if held else 'did not stay'} stopped for {details['watched_s']:.0f} s "
        f"after the thaw (moved {moved:.1f} m, max {vmax:.2f} m/s)"
    )
    if hpc_loss_event(run) is None:
        details["available"] = False
        return (
            "failed",
            "not available: the island raised no HPC loss, so a stop held after the thaw is "
            f"not the island's latch; {car}",
            details,
        )
    return ("passed" if held else "failed"), car, details


def judge_timing(run):
    if not run.faulted:
        return not_applicable(run)
    t0 = run.t0
    if t0 is None:
        return "failed", not_injected(run), {}
    frozen = run.event(run.injector, "frozen")
    marks = {"t0 HPC frozen": t0}
    hb = frozen.get("last_heartbeat")
    if hb:
        marks["last HPC heartbeat received"] = hb["rx_wall"]
    found = hpc_loss_event(run)
    if found:
        marks["island: HPC loss declared"] = found[0]
    mode = first_mode(run, t0)
    if mode:
        marks["island: MRM mode"] = mode[0]
    cmd = None
    if mode:
        cmd = first_after(run.bag.get("/si/command/control_cmd", []), mode[0])
        if cmd:
            marks["island: first command in MRM"] = cmd[0]
    for name, rec in (
        ("I1 stand-in: Autoware command silent", run.event(run.standin, "input_silent")),
        (
            "N2 stand-in: autonomous unavailable",
            run.event_after(run.availability, "autonomous", t0),
        ),
        ("gate: island command silent", run.event(run.gate, "input_silent")),
        ("gate: latched", run.event(run.gate, "latched")),
        ("gate: gear PARK", run.event(run.gate, "gear_park")),
        ("injector: thawed", run.event(run.injector, "thawed")),
        ("gate: island command resumed", run.event(run.gate, "input_resumed")),
    ):
        if rec and rec["t_wall"] >= t0 - 1.0:
            marks[name] = rec["t_wall"]
    stop = standstill_after(run.trace, t0)
    if stop:
        marks["simulator: ego standstill"] = stop
    timeline = sorted(
        ({"t_s": t - t0, "event": k} for k, v in marks.items() for t in [v]), key=lambda r: r["t_s"]
    )
    with open(os.path.join(run.att, "timeline.json"), "w") as fh:
        json.dump({"t0_wall": t0, "tier": run.tier, "events": timeline}, fh, indent=1)

    spans = {
        "detect": (t0, found[0] if found else None),
        "decide": (found[0] if found else None, mode[0] if mode else None),
        "command": (mode[0] if mode else None, cmd[0] if cmd else None),
    }
    ms = {
        k: (b - a) * 1e3 if a is not None and b is not None else None for k, (a, b) in spans.items()
    }
    details = {
        "tier": run.tier,
        "ms": ms,
        "budget_ms": BUDGET_MS,
        "freeze_method": frozen["method"],
    }
    text = ", ".join(f"{k} {'n/a' if v is None else f'{v:.0f} ms'}" for k, v in ms.items())
    return "passed", f"recorded, not judged ({run.tier} tier): {text}", details


def judge_gate(run):
    """Judge the vehicle gate: it published to the car only while armed.

    It armed only on the island's NORMAL. Without the island (tier none) it never armed
    and the ego never moved, whatever Autoware commanded.
    """
    armed = run.event(run.gate, "armed")
    refused = [r for r in run.gate if r.get("event") == "arm_refused"]
    held = run.event(run.gate, "held_while_closed")
    arbiter = run.bag.get("/vehicle/arbiter/control_cmd", [])
    early = [ts for ts, _ in arbiter if armed is None or ts < armed["t_wall"]]
    autoware = run.bag.get("/control/command/control_cmd", [])
    wanted = [ts for ts, m in autoware if m.longitudinal.velocity > 0.1]
    trace = run.trace
    moved = 0.0
    if trace:
        x0, y0 = trace[0][1], trace[0][2]
        moved = max(math.hypot(s[1] - x0, s[2] - y0) for s in trace)
    details = {
        "tier": run.tier,
        "armed": armed is not None,
        "normal_from": armed.get("normal_from") if armed else None,
        "arm_refused": refused,
        "arbiter_before_armed": len(early),
        "autoware_commands_moving": len(wanted),
        "ego_moved_m": moved,
    }
    if early:
        return "failed", f"{len(early)} commands reached the car before the gate armed", details
    if run.tier == "none":
        if armed:
            return "failed", "the gate armed in a run without the island", details
        if moved >= GATE_MOVE_M:
            return "failed", f"the ego moved {moved:.1f} m in a run without the island", details
        if not wanted:
            return (
                "failed",
                "Autoware never commanded motion, so the run shows nothing about the gate",
                details,
            )
        why = (
            f"; arming refused: {refused[0]['topic']} from {', '.join(refused[0]['not_island'])}"
            if refused
            else ""
        )
        return (
            "passed",
            f"no island: the gate never armed and the ego moved {moved:.2f} m while Autoware "
            f"commanded motion {len(wanted)} times{why}",
            details,
        )
    if armed is None:
        return "failed", "the gate never armed: the island never reported NORMAL", details
    held_s = armed["t_wall"] - held["t_wall"] if held else 0.0
    counts = ", ".join(f"{k} {v}" for k, v in sorted((armed.get("held") or {}).items()))
    closed = f" after holding the island's commands for {held_s:.1f} s ({counts})" if held else ""
    return (
        "passed",
        f"armed on {armed['normal_from']} NORMAL{closed}; nothing reached the car before",
        details,
    )


JUDGES = {
    "expectation": judge_expectation,
    "outcome": judge_outcome,
    "latch": judge_latch,
    "timing": judge_timing,
    "gate": judge_gate,
}


def main():
    name, run_dir = sys.argv[1], (
        sys.argv[-1] if len(sys.argv) > 2 else os.environ["SCENSIM_RUN_DIR"]
    )
    run = Run(run_dir)
    verdict, message, details = JUDGES[name](run)
    os.makedirs(run.att, exist_ok=True)
    with open(os.path.join(run.att, f"judge-{name}.json"), "w") as fh:
        json.dump({"verdict": verdict, "message": message, "details": details}, fh, indent=1)
    print(json.dumps({"verdict": verdict, "message": message}))


if __name__ == "__main__":
    main()
