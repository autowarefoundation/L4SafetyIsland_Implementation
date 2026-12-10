# Copied from nano-ros scripts/ci/issue-needs-triage.py at
# NEWSLabNTU/nano-ros@116679610978eebe923f72ff092f39dd51ecc988 (MIT OR
# Apache-2.0) and adapted: the triage label and the labels that mean
# "triaged" come from .github/dev-workflow.toml. Replace it with the shared
# tool when https://github.com/NEWSLabNTU/nano-ros/issues/6210 lands.
"""Label a newly opened issue for triage when nobody has triaged it yet.

Run by needs-triage.yaml.

An issue opened by someone without write access, with none of the labels
that mean "triaged" (roles `triaged_by`: this repository's `component:`
labels), gets the triage label (role `triage`). A maintainer's issue is left
alone, because whoever files it has already decided what it is; so is an
issue that already has such a label. The issue forms add no triage label
themselves: they are synced from Autoware's templates.

Usage (from needs-triage.yaml):
    issue_needs_triage.py --event "$GITHUB_EVENT_PATH" --repo OWNER/REPO
    issue_needs_triage.py --self-test

Triage itself (the first reply, the component and type labels, removing the
triage label) is a maintainer's; `gh issue list --label status:needs-triage`
lists the queue.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys

import dev_workflow

# GitHub's author_association values for people with access here.
MAINTAINERS = {"OWNER", "MEMBER", "COLLABORATOR"}


def wants_label(issue: dict, roles: dev_workflow.Roles | None = None) -> tuple[bool, str]:
    """(label it?, why) for one issue payload."""
    roles = roles or dev_workflow.load()
    label = roles.triage
    labels = [lb["name"] if isinstance(lb, dict) else lb for lb in issue.get("labels") or []]
    if issue.get("pull_request"):
        return False, "a pull request, not an issue"
    if label in labels:
        return False, f"already labelled {label}"
    if (issue.get("user") or {}).get("type") == "Bot":
        return False, "opened by a bot"
    assoc = issue.get("author_association", "NONE")
    if assoc in MAINTAINERS:
        return False, f"opened by a maintainer ({assoc})"
    triaged = roles.triaged_labels(labels)
    if triaged:
        return False, f"already has {', '.join(triaged)}"
    return True, f"opened by {assoc.lower()} with no triaged label"


def self_test(roles: dev_workflow.Roles | None = None, quiet: bool = False) -> int:
    """Check the cases, with this repository's roles.

    `roles` replaces them: the unit test passes the nano-ros defaults, as
    #6210 proposes.
    """
    roles = roles or dev_workflow.load()
    area = roles.area + "island"

    def issue(assoc="NONE", labels=(), bot=False, pr=False):
        d = {
            "number": 1,
            "author_association": assoc,
            "labels": [{"name": n} for n in labels],
            "user": {"type": "Bot" if bot else "User"},
        }
        if pr:
            d["pull_request"] = {"url": "u"}
        return d

    cases = [
        ("a blank issue from an outsider is labelled", issue(), True),
        ("a first-time contributor too", issue("FIRST_TIME_CONTRIBUTOR"), True),
        ("a past contributor (no write access) too", issue("CONTRIBUTOR"), True),
        (
            "an outsider's issue with only a platform label is labelled",
            issue(labels=["platform:host"]),
            True,
        ),
        ("an issue already labelled is left alone", issue(labels=[roles.triage]), False),
        ("a maintainer's blank issue is left alone", issue("MEMBER"), False),
        ("the owner's too", issue("OWNER"), False),
        ("a collaborator's too", issue("COLLABORATOR"), False),
        ("an issue with an area label is triaged", issue(labels=[area]), False),
        ("a bot's issue is left alone", issue(bot=True), False),
        ("a pull request is never labelled", issue(pr=True), False),
    ]
    klass = roles.klass + "task"
    if "class" in roles.triaged_by:
        cases.append(("an issue with a class label is triaged", issue(labels=[klass]), False))
    else:
        cases.append(("a class label alone (a form's) is not triage", issue(labels=[klass]), True))
    bad = 0
    for name, d, want in cases:
        got, why = wants_label(d, roles)
        ok = got == want
        bad += not ok
        if not (quiet and ok):
            print(f"  {'ok  ' if ok else 'FAIL'} {name} ({why})")
    if bad:
        print(f"issue_needs_triage self-test: FAILED ({bad})")
        return 1
    if not quiet:
        print(f"issue_needs_triage self-test: OK ({len(cases)} checks)")
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--event", help="the issues event payload ($GITHUB_EVENT_PATH)")
    ap.add_argument("--repo", help="OWNER/REPO")
    ap.add_argument("--dry-run", action="store_true", help="decide, do not label")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()
    if self_test(quiet=True):
        print(
            "issue_needs_triage: the decision fails its own self-test; not labelling",
            file=sys.stderr,
        )
        return 2
    if not a.event or not a.repo:
        ap.error("--event and --repo are required")
    with open(a.event, encoding="utf-8") as f:
        issue = json.load(f).get("issue") or {}
    n = issue.get("number")
    label, why = wants_label(issue)
    print(f"issue_needs_triage: #{n}: {'label' if label else 'leave'} ({why})")
    if label and not a.dry_run:
        subprocess.run(
            [
                "gh",
                "issue",
                "edit",
                str(n),
                "--repo",
                a.repo,
                "--add-label",
                dev_workflow.load().triage,
            ],
            check=True,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
