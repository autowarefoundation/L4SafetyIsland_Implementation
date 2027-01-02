"""The run page of the case: verdict table and timeline, as Markdown, from the artifacts.

    python3 report.py <artifacts dir>     prints Markdown; exit 0 when every run passed and
                                          every judge passed, 1 when any failed, 2 when no
                                          run left a result

No ROS needed: it reads result.json, judges/*.json (scensim's records of the judges) and
attachments/case/{timeline,judge-*}.json.
"""

import glob
import json
import os
import sys

ORDER = ["expectation", "b4", "actuators", "outcome", "latch", "timing", "gate"]


def load(path):
    try:
        with open(path) as fh:
            return json.load(fh)
    except (OSError, ValueError):
        return None


def cell(text):
    return str(text).replace("|", "\\|").replace("\n", " ")


def render(run_dir, out):
    result = load(os.path.join(run_dir, "result.json")) or {}
    verdict = result.get("verdict", "missing")
    ok = verdict == "passed"
    out.append(f"### {os.path.basename(run_dir)}\n")
    out.append("| Check | Verdict | Finding |")
    out.append("| --- | --- | --- |")
    out.append(f"| scenario (scensim) | {verdict} | {cell(result.get('reason') or '')} |")
    judges = {}
    for path in glob.glob(os.path.join(run_dir, "judges", "*.json")):
        rec = load(path) or {}
        judges[rec.get("name") or os.path.basename(path)[:-5]] = rec
    for name in ORDER + sorted(set(judges) - set(ORDER)):
        rec = judges.get(name)
        if rec is None:
            out.append(f"| {name} | not run | |")
            ok = False
            continue
        v = rec.get("verdict", "error")
        if v == "off":
            continue
        message = rec.get("message", "")
        if v != "passed":
            ok = False
            if "not available" in message:
                v = f"{v} (n/a)"
        out.append(f"| {name} | {v} | {cell(message)} |")
    graph = load(os.path.join(run_dir, "attachments", "case", "graph_check.json"))
    if graph is None:
        out.append("| graph preflight | not run | no graph_check.json |")
        ok = False
    elif graph.get("collisions"):
        ok = False
        for c in graph["collisions"]:
            what = (
                f"topic {c['topic']} published"
                if "topic" in c
                else f"service {c['service']} served"
            )
            out.append(
                f"| graph preflight | failed | {cell(what)} by the HPC "
                f"({cell(', '.join(c['hpc']))}) and the island ({cell(', '.join(c['island']))}) |"
            )
    else:
        out.append(
            f"| graph preflight | passed | {graph.get('topics')} topics and "
            f"{graph.get('services')} services, none published or served by both the HPC and "
            f"the island ({cell(', '.join(graph.get('island_nodes', [])))}) |"
        )
    timeline = load(os.path.join(run_dir, "attachments", "case", "timeline.json"))
    if timeline:
        out.append("")
        out.append(f"Timeline (tier {timeline.get('tier')}, t0 = the first fault injected):\n")
        out.append("| t - t0 (s) | Event |")
        out.append("| ---: | --- |")
        for ev in timeline.get("events", []):
            out.append(f"| {ev['t_s']:+.3f} | {cell(ev['event'])} |")
    out.append("")
    return ok


def main():
    root = sys.argv[1]
    runs = sorted(d for d in glob.glob(os.path.join(root, "runs", "*")) if os.path.isdir(d))
    out = ["## Fault cases: verdicts\n"]
    if not runs:
        out.append("No run left a result: see stack.log and runs.log in the artifacts.")
        print("\n".join(out))
        return 2
    results = [render(d, out) for d in runs]
    ok = all(results)
    print("\n".join(out))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
