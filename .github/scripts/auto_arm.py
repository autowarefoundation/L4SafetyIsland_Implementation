"""Arm auto-merge on a maintainer's pull request, within the per-author cap (auto-arm.yaml).

A pull request is armed (`gh pr merge --auto --squash`) when its author has
the maintain or admin role and has at most CAP open pull requests in this
repository that are not drafts, this one included (CONTRIBUTING.md, "At most
5 ready pull requests per operator"). Past the cap it is not armed, and the
author is told why in one comment; a pull request that already carries that
comment gets no second one, on reopen or a later ready_for_review.

The decision is `decide()`, a pure function tested by test_auto_arm.py.

  auto_arm.py --repo OWNER/NAME --pr N --author LOGIN   (token in GH_TOKEN)
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys

CAP = 5
ARM_ROLES = ("maintain", "admin")
MARKER = "<!-- auto-arm: cap -->"


def decide(role: str, ready_count: int, commented: bool, cap: int = CAP) -> dict:
    """Return {"action": "skip"|"arm"|"cap", "reason": str, "comment": bool}.

    `ready_count` is the author's open non-draft pull requests in the
    repository, this one included; `commented` is whether this pull request
    already carries the cap comment.
    """
    if role not in ARM_ROLES:
        return {"action": "skip", "reason": f"the author's role is {role}", "comment": False}
    if ready_count > cap:
        return {
            "action": "cap",
            "reason": f"the author has {ready_count} ready pull requests, more than {cap}",
            "comment": not commented,
        }
    return {"action": "arm", "reason": f"{ready_count} of {cap} ready", "comment": False}


def cap_comment(author: str, pr: int, ready_count: int, cap: int = CAP) -> str:
    """Return the comment that tells the author why the pull request is not armed."""
    return (
        f"{MARKER}\n@{author} auto-merge was not armed: you have {ready_count} open pull "
        f"requests that are ready for review in this repository, and the cap is {cap} per "
        "author (CONTRIBUTING.md, AI-assisted contributions). Convert some to drafts or wait "
        f"for one to merge, then arm this one with `gh pr merge --auto --squash {pr}`, or convert "
        "it to a draft and mark it ready again."
    )


def gh(args: list[str]) -> str:
    r = subprocess.run(["gh", *args], capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"gh {' '.join(args[:3])}: {r.stderr.strip()}")
    return r.stdout


def role_of(repo: str, author: str) -> str:
    try:
        return gh(
            ["api", f"repos/{repo}/collaborators/{author}/permission", "--jq", ".role_name"]
        ).strip()
    except RuntimeError:
        return "none"


def ready_count(repo: str, author: str) -> int:
    out = gh(
        [
            "pr",
            "list",
            "--repo",
            repo,
            "--author",
            author,
            "--state",
            "open",
            "--limit",
            "200",
            "--json",
            "isDraft",
        ]
    )
    return sum(1 for p in json.loads(out) if not p["isDraft"])


def has_cap_comment(repo: str, pr: int) -> bool:
    out = gh(["api", "--paginate", f"repos/{repo}/issues/{pr}/comments", "--jq", ".[].body"])
    return MARKER in out


def run(repo: str, pr: int, author: str) -> int:
    role = role_of(repo, author)
    count = ready_count(repo, author) if role in ARM_ROLES else 0
    commented = has_cap_comment(repo, pr) if count > CAP else False
    act = decide(role, count, commented)
    print(f"#{pr} by {author}: {act['action']} ({act['reason']})")
    if act["action"] == "arm":
        gh(["pr", "merge", "--auto", "--squash", "--repo", repo, str(pr)])
    elif act["comment"]:
        gh(["pr", "comment", "--repo", repo, str(pr), "--body", cap_comment(author, pr, count)])
    return 0


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    p.add_argument("--repo", required=True)
    p.add_argument("--pr", type=int, required=True)
    p.add_argument("--author", required=True)
    a = p.parse_args(argv)
    return run(a.repo, a.pr, a.author)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
