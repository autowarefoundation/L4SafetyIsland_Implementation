"""Decide the `safety-review` check of a pull request.

A pull request that touches a safety-core path (.github/safety-core.toml)
passes only when a reviewer other than the author, with write, maintain or
admin permission, has approved its head commit as their latest review. An
approval of an earlier commit does not count, as with the ruleset's
dismissal of stale reviews. A pull request that touches no safety-core path
passes. A merge group passes: its pull requests passed before they were
queued.

    python3 -B .github/scripts/check_safety_review.py --core .github/safety-core.toml

reads GITHUB_EVENT_NAME, GITHUB_EVENT_PATH, GITHUB_REPOSITORY and calls the
API with `gh` (GH_TOKEN). It never runs pull request code.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from typing import Callable
from typing import Iterable

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11
    import tomli as tomllib

BRINGUP = "src/autoware_safety_island_bringup"
WRITE_ROLES = {"admin", "maintain", "write"}
WRITE_PERMISSIONS = {"admin", "write"}
STATE_REVIEWS = {"APPROVED", "CHANGES_REQUESTED", "DISMISSED"}


def node_globs(node: dict) -> list[str]:
    """Return the globs of one [[node]] entry of safety-core.toml."""
    name, package = node["name"], node["package"]
    globs = []
    module = node.get("module")
    if module:
        globs += [f"crates/si-nodes/src/{module}.rs", f"crates/si-nodes/src/{module}/**"]
    globs += [
        f"src/{package}/**",
        f"{BRINGUP}/launch/nodes/{name}.*",
        f"{BRINGUP}/launch/expect/{name}.*",
        f"{BRINGUP}/config/*/{name}.param.yaml",
    ]
    return globs


def load_core(text: str) -> list[str]:
    """Return all safety-core globs of the TOML text of safety-core.toml."""
    doc = tomllib.loads(text)
    globs = []
    for node in doc.get("node", []):
        missing = {"id", "name", "package"} - node.keys()
        if missing:
            raise ValueError(f"safety-core.toml: node {node} lacks {sorted(missing)}")
        globs += node_globs(node)
    globs += doc.get("paths", {}).get("globs", [])
    if not globs:
        raise ValueError("safety-core.toml: no paths")
    return globs


def glob_regex(glob: str) -> re.Pattern:
    """Compile a path glob: `**` spans segments, `*` and `?` stay in one."""
    out = []
    i = 0
    while i < len(glob):
        if glob.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
        elif glob.startswith("**", i):
            out.append(".*")
            i += 2
        elif glob[i] == "*":
            out.append("[^/]*")
            i += 1
        elif glob[i] == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(glob[i]))
            i += 1
    return re.compile("".join(out) + r"\Z")


def touched(paths: Iterable[str], globs: list[str]) -> list[str]:
    """Return the paths that match a safety-core glob, sorted."""
    patterns = [glob_regex(g) for g in globs]
    return sorted({p for p in paths if any(r.match(p) for r in patterns)})


def changed_paths(files: list[dict]) -> list[str]:
    """Return the new and old paths of the pull request's changed files."""
    paths = []
    for f in files:
        paths.append(f["filename"])
        if f.get("previous_filename"):
            paths.append(f["previous_filename"])
    return paths


def has_write(permission: dict) -> bool:
    """Tell whether a collaborator-permission response grants write or more."""
    return (
        permission.get("role_name") in WRITE_ROLES
        or permission.get("permission") in WRITE_PERMISSIONS
    )


def approvers(
    reviews: list[dict], author: str, head_sha: str, can_write: Callable[[str], bool]
) -> list[str]:
    """Return the qualifying reviewers whose latest review approves the head commit.

    The latest review of a reviewer is the last one that carries a state
    (approved, changes requested, dismissed); a comment does not replace an
    approval, as on GitHub.
    """
    latest: dict[str, dict] = {}
    for review in reviews:
        user = (review.get("user") or {}).get("login")
        if user and review.get("state") in STATE_REVIEWS:
            latest[user] = review
    return sorted(
        user
        for user, review in latest.items()
        if review["state"] == "APPROVED"
        and review.get("commit_id") == head_sha
        and user.lower() != author.lower()
        and can_write(user)
    )


def decide(
    paths: list[str],
    globs: list[str],
    reviews: list[dict],
    author: str,
    head_sha: str,
    can_write: Callable[[str], bool],
    complete: bool = True,
) -> tuple[bool, str]:
    """Return the check's verdict and the message that explains it.

    An incomplete file list (the API lists at most 3000 files) counts as
    touching the safety core.
    """
    core = touched(paths, globs)
    if not complete:
        core.append("(the file list is incomplete: more files than the API lists)")
    if not core:
        return True, "safety-review: passed -- no safety-core path touched"
    ok = approvers(reviews, author, head_sha, can_write)
    if ok:
        return True, (
            f"safety-review: passed -- {len(core)} safety-core file(s), "
            f"head commit approved by {', '.join(ok)}"
        )
    lines = [
        "safety-review: FAILED -- this pull request touches the safety core "
        "(.github/safety-core.toml):",
        *[f"  {p}" for p in core],
        "It needs an approving review of its head commit from a reviewer other than "
        "the author with write access: assign a reviewer on the pull request.",
    ]
    return False, "\n".join(lines)


def gh_json_lines(path: str) -> list[dict]:
    """Return every element of a paginated list endpoint."""
    out = subprocess.run(
        ["gh", "api", "--paginate", path, "--jq", ".[]"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return [json.loads(line) for line in out.splitlines() if line.strip()]


def gh_json(path: str) -> dict:
    out = subprocess.run(["gh", "api", path], capture_output=True, text=True, check=True)
    return json.loads(out.stdout)


def permission_lookup(repo: str) -> Callable[[str], bool]:
    cache: dict[str, bool] = {}

    def can_write(user: str) -> bool:
        if user not in cache:
            try:
                cache[user] = has_write(gh_json(f"repos/{repo}/collaborators/{user}/permission"))
            except subprocess.CalledProcessError:
                cache[user] = False
        return cache[user]

    return can_write


def summarize(message: str) -> None:
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write("```text\n" + message + "\n```\n")


def run(core_path: Path) -> int:
    event = os.environ["GITHUB_EVENT_NAME"]
    if event == "merge_group":
        print("safety-review: passed -- merge group; each pull request passed before queueing")
        return 0
    payload = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    repo = os.environ["GITHUB_REPOSITORY"]
    number = payload["pull_request"]["number"]
    pr = gh_json(f"repos/{repo}/pulls/{number}")
    globs = load_core(core_path.read_text(encoding="utf-8"))
    files = gh_json_lines(f"repos/{repo}/pulls/{number}/files?per_page=100")
    reviews = gh_json_lines(f"repos/{repo}/pulls/{number}/reviews?per_page=100")
    ok, message = decide(
        changed_paths(files),
        globs,
        reviews,
        pr["user"]["login"],
        pr["head"]["sha"],
        permission_lookup(repo),
        complete=len(files) >= pr.get("changed_files", 0),
    )
    print(message)
    summarize(message)
    if not ok:
        print("::error title=safety-review::assign a reviewer on the pull request")
    return 0 if ok else 1


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--core", type=Path, required=True, help="path of safety-core.toml")
    args = parser.parse_args(argv)
    return run(args.core)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
