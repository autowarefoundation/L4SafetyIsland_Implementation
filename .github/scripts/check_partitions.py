"""Check an image's partition map against what its board realized.

The partitions of design V1.0 section 9.1 are the `[tasks.<partition>]` sched
tasks of the bringup's system.toml. nano-ros realizes them on the board's
kernel and writes the result, its priority plan, beside the image build
(`nros_priority_plan.json`); a partition the board could not realize as asked
is a degradation there (NROS-0026, the scheduling wiring matrix). Design
section 9.3 risk 3 asks for the P0/P1/P2 bands to be checked against it.

The check, per image:

- the board realized every sched task as asked: no degradation;
- each partition is at a kernel priority inside the board's range, in the
  order of section 9.1 (P0 most urgent, P4 least), each strictly below the
  one before it;
- no other sched task of the image shares a P0, P1 or P2 priority;
- P3, P3s and P4 stay below the transport band, so an overload there never
  starves the middleware;
- an image of the system launch file has all three P0-P2 bands;
- the sched tasks run as RTOS tasks of their own, so a partition preempts a
  less urgent one: the plan's `executor_shape` is "sched_tasks" where nano-ros
  records it, otherwise the generated entry calls `run_levels` or `run_sched_tasks`,
  not `run_components` (one executor, the partitions as priority contexts in it);
- every node of an image of the system launch file is a member of a partition:
  a node bound to none runs on the boot task, below every partition.

Usage: check_partitions.py IMAGE [--system SYSTEM_TOML] [--build-dir DIR]
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys

DEFAULT = "src/autoware_safety_island_bringup/system.toml"
PARTITIONS = ["p0", "p1", "p2", "p3", "p3s", "p4"]
BANDS = PARTITIONS[:3]
BELOW_TRANSPORT = PARTITIONS[3:]


def urgency(priority: int, direction: str) -> int:
    """Return a number that grows with urgency on a board of this direction."""
    if direction == "bigger-is-urgent":
        return priority
    if direction == "smaller-is-urgent":
        return -priority
    raise ValueError(f"unknown priority direction {direction!r}")


def check(plan: dict, require_bands: bool) -> tuple[list[str], list[str]]:
    """Return (report lines, failures) for one image's priority plan."""
    lines, failures = [], []
    board = plan["plan"]
    direction = board["direction"]
    low, high = board["range"]
    transport = board.get("reserved", {}).get("transport")
    for degradation in plan.get("degradations", []):
        failures.append(f"realized weaker than asked: {degradation}")
    tasks = {task["name"]: task for task in plan.get("sched_tasks", [])}
    present = [name for name in PARTITIONS if name in tasks]
    for name in present:
        task = tasks[name]
        members = ", ".join("/".join(member) for member in task.get("members", []))
        lines.append(f"{name:4} priority {task['priority']:>3}  {members}")
        if not low <= task["priority"] <= high:
            failures.append(
                f"{name}: priority {task['priority']} outside the board's range {low}-{high}"
            )
    for upper, lower in zip(present, present[1:]):
        if urgency(tasks[lower]["priority"], direction) >= urgency(
            tasks[upper]["priority"], direction
        ):
            failures.append(
                f"{lower} (priority {tasks[lower]['priority']}) is not below "
                f"{upper} (priority {tasks[upper]['priority']})"
            )
    for band in BANDS:
        if band not in tasks:
            continue
        for name, task in tasks.items():
            if name != band and task["priority"] == tasks[band]["priority"]:
                failures.append(f"{name} shares {band}'s priority {task['priority']}")
    if transport:
        floor = min(urgency(p, direction) for p in transport)
        for name in BELOW_TRANSPORT:
            if name in tasks and urgency(tasks[name]["priority"], direction) >= floor:
                failures.append(
                    f"{name} (priority {tasks[name]['priority']}) is not below the transport band {transport}"
                )
        above = [
            name
            for name in BANDS
            if name in tasks and urgency(tasks[name]["priority"], direction) > floor
        ]
        if above:
            lines.append(f"above the transport band {transport}: {', '.join(above)}")
    if require_bands:
        failures.extend(f"{band}: missing" for band in BANDS if band not in tasks)
    return lines, failures


RUN_CALL = re.compile(r"[A-Za-z_:]*run_(?:sched_tasks|levels|components)\w*\(")
SPAWNS = ("run_sched_tasks", "run_levels")


def executor_shape(plan: dict, entries: list[str]) -> tuple[list[str], list[str]]:
    """Return (report lines, failures) for how the image runs its sched tasks.

    `entries` are the texts of the image's generated entry files, read only
    when the plan does not record `executor_shape`.
    """
    spawned = [t["name"] for t in plan.get("sched_tasks", []) if t.get("members")]
    if len(spawned) < 2:
        return [], []
    shape = plan.get("executor_shape")
    if shape is not None:
        lines = [f"executor shape: {shape}"]
        if shape != "sched_tasks":
            return lines, [
                f"executor shape {shape!r}: the partitions do not run as tasks of their own"
            ]
        return lines, []
    calls = sorted({call for text in entries for call in RUN_CALL.findall(text)})
    lines = [f"entry calls: {', '.join(calls) or 'none found'}"]
    if any(spawn in call for call in calls for spawn in SPAWNS):
        return lines, []
    if calls:
        return lines, [
            "the entry runs one executor (run_components): the partitions do not run as tasks of their own"
        ]
    return lines, ["no generated entry found to tell how the sched tasks run"]


def unbound(plan: dict, nodes: list[str]) -> list[str]:
    """Return the nodes that are a member of no sched task of the plan."""
    bound = {
        member[0] for task in plan.get("sched_tasks", []) for member in task.get("members", [])
    }
    return [node for node in nodes if node not in bound]


def image_nodes(plan_file: Path) -> list[str]:
    """Return the nodes the image launches, from the entity inventory beside its plan."""
    inventory = json.loads((plan_file.parent / "nros" / "entity_inventory.json").read_text())
    return [
        component["component"]
        for component in inventory.get("components", [])
        if component.get("declaration") != "not-launched"
    ]


def entry_texts(plan_file: Path) -> list[str]:
    """Return the texts of the generated entry files beside a priority plan."""
    return [
        path.read_text(errors="replace")
        for path in sorted(plan_file.parent.glob("*_nros_main_generated.*"))
    ]


def plan_path(build_dir: Path, bringup: str, image: str) -> Path:
    """Return the priority plan nano-ros wrote for the image's build."""
    found = sorted(
        path
        for directory in build_dir.glob(f"*-{bringup}-{image}")
        for path in directory.rglob("nros_priority_plan.json")
    )
    if len(found) != 1:
        raise FileNotFoundError(
            f"{len(found)} priority plans for image {image} under {build_dir}; build it with `nros build {image}`"
        )
    return found[0]


def image_table(text: str, image: str) -> list[str] | None:
    """Return the key lines of [image.<image>] in system.toml, None if absent.

    Line-based, so the CI container needs no TOML library.
    """
    lines, inside = None, False
    for line in text.splitlines():
        table = re.match(r"^\s*\[(?P<name>[^\]]+)\]", line)
        if table:
            inside = table.group("name").strip() == f"image.{image}"
            if inside:
                lines = []
            continue
        if inside and line.strip() and not line.lstrip().startswith("#"):
            lines.append(line.strip())
    return lines


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("image")
    parser.add_argument("--system", default=DEFAULT)
    parser.add_argument("--build-dir", default="build")
    args = parser.parse_args(argv)
    table = image_table(Path(args.system).read_text(), args.image)
    if table is None:
        print(f"FAIL no image {args.image} in {args.system}")
        return 1
    bringup = Path(args.system).parent.name
    path = plan_path(Path(args.build_dir), bringup, args.image)
    plan = json.loads(path.read_text())
    deployment = not any(line.startswith("launch") for line in table)
    lines, failures = check(plan, require_bands=deployment)
    loose = unbound(plan, image_nodes(path))
    if loose:
        lines.append(f"in no partition: {', '.join(loose)}")
        if deployment:
            failures.extend(f"{node}: bound to no partition" for node in loose)
    shape_lines, shape_failures = executor_shape(plan, entry_texts(path))
    lines += shape_lines
    failures += shape_failures
    print(f"{args.image} on {plan['sched_task_key']} ({path})")
    for line in lines:
        print(f"  {line}")
    for failure in failures:
        print(f"FAIL {failure}")
    if not failures:
        print("ok   partition map realized as stated")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
