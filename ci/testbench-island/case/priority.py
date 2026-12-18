# cspell:ignore caselog setpriority
"""Raise the ego pilot's processes (the HPC tier and the simulated car) to L4SI_HPC_NICE.

Autoware's NDT align at the scenario's reset is CPU-bound: 230 to 400 CPU-seconds, which
took 40 s with six cores and over 120 s (the reset's bound) with two, on a host shared with
other work. Run as the attachment starts, after the pilots are ready and before SSv2
resets the ego, this sets every thread of every process under the ego pilot's launch to
L4SI_HPC_NICE (default -10; empty or 0: leave them). Threads started later inherit it from
the thread that starts them. Lowering a nice value needs RLIMIT_NICE (the compose file's
`ulimits: nice`); without it each thread is left as it was and the record says so.
"""

import glob
import os
import resource
import sys

from caselog import EventLog
from injector import children
from injector import ego_pilot_pid


def main():
    log = EventLog("priority")
    value = os.environ.get("L4SI_HPC_NICE", "-10").strip()
    if not value or value == "0":
        log.write("left", reason="L4SI_HPC_NICE is unset or 0")
        return 0
    nice = int(value)
    root, stack = ego_pilot_pid()
    if root is None:
        log.write("left", reason="no ego pilot in scensim's stack.json")
        return 0
    tree, todo, pids = children(), [root], [root]
    while todo:
        for child in tree.get(todo.pop(), []):
            pids.append(child)
            todo.append(child)
    done, refused = 0, {}
    for pid in pids:
        for task in glob.glob(f"/proc/{pid}/task/*"):
            tid = int(os.path.basename(task))
            try:
                os.setpriority(os.PRIO_PROCESS, tid, nice)
                done += 1
            except ProcessLookupError:
                pass
            except PermissionError as e:
                refused[str(e)] = refused.get(str(e), 0) + 1
    log.write(
        "set",
        nice=nice,
        processes=len(pids),
        threads=done,
        refused=refused,
        rlimit_nice=list(resource.getrlimit(resource.RLIMIT_NICE)),
        stack=stack,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
