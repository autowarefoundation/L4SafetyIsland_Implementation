# Copied from nano-ros scripts/ci/issue-claim.py at
# NEWSLabNTU/nano-ros@116679610978eebe923f72ff092f39dd51ecc988 (MIT OR
# Apache-2.0) and adapted: label names come from .github/dev-workflow.toml,
# a claim also needs the ready label, an open blocking issue can refuse it,
# `/unclaim` is kept beside `/release`, and a claim that takes is answered
# with the expiry rule. Replace it with the
# shared tool when https://github.com/NEWSLabNTU/nano-ros/issues/6210 lands.
"""`/claim`, `/release` and `/unclaim` on a GitHub issue (claim.yaml).

A comment on an ISSUE (never a pull request) whose body starts with one of
the commands:

  /claim [session name]
            assigns the commenter, but only when ALL of these hold:
              1. the commenter is an OWNER, MEMBER or COLLABORATOR of the
                 repository (the comment's `author_association`);
              2. the issue is open;
              3. it carries the ready label (role `ready`);
              4. it has no assignee;
              5. it carries none of the hold labels (role `hold`);
              6. no OPEN pull request is linked to it;
              7. when the role `open_blocker_holds` is on, no OPEN issue
                 blocks it (GitHub's issue dependencies, "blocked by").
            Otherwise it replies naming every reason that failed, each
            open blocker by number.
  /release, /unclaim
            unassigns the commenter when they are assigned; otherwise it
            replies with why not.

The rest of the `/claim` line is the session name: every agent session of an
operator acts through the operator's one GitHub account, so the assignee says
only who answers for the item. board_status.py writes the name into the
board's Owner field; `/release` clears it. This script reports what it did on
$GITHUB_OUTPUT (`outcome=assign|unassign|none`, `owner=<name>`) so the board
step acts only on a claim that took.

LINKED PULL REQUEST means one in the issue's `closedByPullRequestsReferences`:
a closing keyword in the pull request, or a link in its Development sidebar.
A passing mention is not a link. Closed and merged pull requests do not block.
A closed blocking issue does not block either.

The decision is `decide()`, a pure function of the comment and the issue's
state, tested offline by the self-test.

  issue_claim.py --run --repo OWNER/NAME --issue N --comment-id ID
                 (reads COMMENT_BODY, COMMENT_AUTHOR and COMMENT_ASSOCIATION)
  issue_claim.py --decide STATE.json   print the action for a state (offline)
  issue_claim.py --self-test           the cases alone; every mode runs them first
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from typing import Any

from claim import CLAIM_DAYS
import dev_workflow

# The comment's `author_association` values that may claim. Anything else,
# including an absent value, refuses: the rule fails closed.
CLAIM_ASSOCIATIONS = ("OWNER", "MEMBER", "COLLABORATOR")
RELEASE_COMMANDS = ("/release", "/unclaim")
COMMANDS = ("/claim", *RELEASE_COMMANDS)
OWNER_MAX = 64


def command_of(body: str) -> str | None:
    """Return the command a comment body starts with, or None.

    The first whitespace-separated word must be exactly the command, so
    `/claimed` is not one, and a command quoted later in a comment is not
    either.
    """
    words = (body or "").split(maxsplit=1)
    if words and words[0].lower() in COMMANDS:
        return words[0].lower()
    return None


def claim_name(body: str) -> str:
    """Return the session name after `/claim` on the command's line, or ""."""
    first = (body or "").strip().splitlines()[0] if (body or "").strip() else ""
    words = first.split(maxsplit=1)
    if len(words) == 2 and words[0].lower() == "/claim":
        return words[1].strip()[:OWNER_MAX]
    return ""


def report_outcome(outcome: str, owner: str = "") -> None:
    """`outcome` and `owner` for the workflow's next step, when it has one."""
    path = os.environ.get("GITHUB_OUTPUT")
    if not path:
        return
    with open(path, "a", encoding="utf-8") as fh:
        fh.write(f"outcome={outcome}\nowner={owner.replace(chr(10), ' ')}\n")


def _ref(item: dict[str, Any], repo: str) -> str:
    other = item.get("repo")
    if other and other != repo:
        return f"{other}#{item['number']}"
    return f"#{item['number']}"


def _who(logins: list[str]) -> str:
    return ", ".join(f"@{x}" for x in logins)


def decide(
    body: str,
    actor: str,
    state: dict[str, Any],
    association: str = "",
    roles: dev_workflow.Roles | None = None,
) -> dict[str, Any]:
    """Return the action for one comment.

    `state` is the issue as fetched:

        {"repo": "o/n", "state": "OPEN|CLOSED", "assignees": [login],
         "labels": [name],
         "linked_prs": [{"number": n, "state": "OPEN|CLOSED|MERGED", "repo": "o/n"}],
         "blocked_by": [{"number": n, "state": "OPEN|CLOSED", "repo": "o/n"}]}

    Returns {"action": "none"|"assign"|"unassign"|"refuse", ...}; a refusal
    carries `reasons` (one line each) and the `comment` to post.
    """
    roles = roles or dev_workflow.load()
    cmd = command_of(body)
    if cmd is None:
        return {"action": "none"}
    repo = state.get("repo", "")
    assignees = list(state.get("assignees", []))
    labels = list(state.get("labels", []))
    have = {x.casefold(): x for x in labels}
    reasons: list[str] = []

    if cmd == "/claim":
        if association not in CLAIM_ASSOCIATIONS:
            reasons.append(
                "only a repository owner, member or collaborator may claim "
                f"(your association is {association or 'unknown'})"
            )
        if state.get("state") != "OPEN":
            reasons.append(f"the issue is {str(state.get('state') or 'not open').lower()}")
        if roles.ready and roles.ready.casefold() not in have:
            reasons.append(f"it is not labelled `{roles.ready}`")
        if assignees:
            if actor in assignees:
                reasons.append(f"it is already assigned to you ({_who(assignees)})")
            else:
                reasons.append(f"it is already assigned to {_who(assignees)}")
        for lab in roles.hold:
            if lab.casefold() in have:
                reasons.append(f"it carries the label `{have[lab.casefold()]}`")
        for pr in state.get("linked_prs", []):
            if pr.get("state") == "OPEN":
                reasons.append(f"it has an open linked pull request, {_ref(pr, repo)}")
        if roles.open_blocker_holds:
            for issue in state.get("blocked_by", []):
                if issue.get("state") == "OPEN":
                    reasons.append(f"it is blocked by {_ref(issue, repo)}, which is open")
        if not reasons:
            return {"action": "assign", "login": actor}
        ready = f"the label `{roles.ready}`, " if roles.ready else ""
        tail = (
            "A claim needs a repository owner, member or collaborator, an open issue, "
            + ready
            + "no assignee, none of the labels "
            + ", ".join(f"`{x}`" for x in roles.hold)
            + (
                ", no open linked pull request and no open blocking issue."
                if roles.open_blocker_holds
                else ", and no open linked pull request."
            )
        )
    else:
        if actor in assignees:
            return {"action": "unassign", "login": actor}
        if not assignees:
            reasons.append("it has no assignee")
        else:
            reasons.append(f"it is assigned to {_who(assignees)}, not to you")
        tail = f"`{cmd}` unassigns only the commenter."

    comment = (
        f"@{actor} `{cmd}` refused:\n\n" + "".join(f"- {r}\n" for r in reasons) + f"\n{tail}\n"
    )
    return {"action": "refuse", "command": cmd, "reasons": reasons, "comment": comment}


def assigned_comment(actor: str, owner: str) -> str:
    """Return the reply to a claim that took."""
    who = f"@{actor} ({owner})" if owner else f"@{actor}"
    return (
        f"Assigned to {who}. The claim expires after {CLAIM_DAYS} days unless a pull "
        "request linked to this issue (`Closes #<number>` in its description) is open. "
        "Comment `/release` to release it earlier."
    )


def assign_outcome(actor: str, assignees_after: list[str]) -> str | None:
    """None when the assignment took; otherwise the comment to post.

    GitHub's add-assignees call answers 201 and silently drops a login it
    will not assign, so the result is read back rather than trusted.
    """
    if actor in assignees_after:
        return None
    return (
        f"@{actor} `/claim` could not be applied: GitHub did not accept you as "
        "an assignee of this issue (an assignee needs access to the repository).\n"
    )


# ---------------------------------------------------------------------------
# network: --run only

QUERY = """
query($o:String!,$r:String!,$n:Int!){
  repository(owner:$o,name:$r){
    issue(number:$n){
      state
      assignees(first:50){nodes{login}}
      labels(first:100){nodes{name}}
      closedByPullRequestsReferences(first:50, includeClosedPrs:true){
        nodes{number state repository{nameWithOwner}}
      }
      blockedBy(first:50){nodes{number state repository{nameWithOwner}}}
    }
  }
}
"""


def gh(args: list[str]) -> str:
    r = subprocess.run(["gh", *args], capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"gh {' '.join(args[:3])}: {r.stderr.strip()}")
    return r.stdout


def fetch_state(repo: str, issue: int) -> dict[str, Any]:
    owner, name = repo.split("/", 1)
    out = gh(
        [
            "api",
            "graphql",
            "-f",
            f"query={QUERY}",
            "-f",
            f"o={owner}",
            "-f",
            f"r={name}",
            "-F",
            f"n={issue}",
        ]
    )
    node = json.loads(out)["data"]["repository"]["issue"]
    return parse_state(repo, node)


def parse_state(repo: str, node: dict[str, Any]) -> dict[str, Any]:
    return {
        "repo": repo,
        "state": node["state"],
        "assignees": [a["login"] for a in node["assignees"]["nodes"]],
        "labels": [x["name"] for x in node["labels"]["nodes"]],
        "linked_prs": [
            {"number": p["number"], "state": p["state"], "repo": p["repository"]["nameWithOwner"]}
            for p in node["closedByPullRequestsReferences"]["nodes"]
        ],
        "blocked_by": [
            {"number": b["number"], "state": b["state"], "repo": b["repository"]["nameWithOwner"]}
            for b in (node.get("blockedBy") or {}).get("nodes", [])
        ],
    }


def post_comment(repo: str, issue: int, text: str) -> None:
    gh(["api", "-X", "POST", f"repos/{repo}/issues/{issue}/comments", "-f", f"body={text}"])


def run(repo: str, issue: int, comment_id: int, body: str, actor: str, association: str) -> int:
    state = fetch_state(repo, issue)
    act = decide(body, actor, state, association)
    print(
        f"#{issue} ({state['state']}) by @{actor} ({association or 'no association'}): "
        f"assignees={state['assignees']} labels={state['labels']} "
        f"linked={[(p['number'], p['state']) for p in state['linked_prs']]} "
        f"blocked_by={[(b['number'], b['state']) for b in state['blocked_by']]}"
    )
    print(f"action: {act['action']}")
    kind = act["action"]
    if kind == "none":
        report_outcome("none")
        return 0
    if kind == "refuse":
        for r in act["reasons"]:
            print(f"  {r}")
        post_comment(repo, issue, act["comment"])
        report_outcome("none")
        return 0
    path = f"repos/{repo}/issues/{issue}/assignees"
    if kind == "assign":
        out = gh(["api", "-X", "POST", path, "-f", f"assignees[]={actor}"])
        after = [a["login"] for a in json.loads(out).get("assignees", [])]
        msg = assign_outcome(actor, after)
        if msg:
            print("  GitHub did not accept the assignee")
            post_comment(repo, issue, msg)
            report_outcome("none")
            return 0
        post_comment(repo, issue, assigned_comment(actor, claim_name(body)))
    else:
        gh(["api", "-X", "DELETE", path, "-f", f"assignees[]={actor}"])
        gh(
            [
                "api",
                "-X",
                "POST",
                f"repos/{repo}/issues/comments/{comment_id}/reactions",
                "-f",
                "content=+1",
            ]
        )
    print(f"  {kind}ed @{actor}")
    report_outcome(kind, claim_name(body) if kind == "assign" else "")
    return 0


# ---------------------------------------------------------------------------
# self-test: every refusal, every success, the parsing


def self_test(quiet: bool = False, roles: dev_workflow.Roles | None = None) -> int:
    """Check the cases, with this repository's roles.

    `roles` replaces them: the unit test passes the nano-ros defaults, as
    #6210 proposes.
    """
    roles = roles or dev_workflow.load()
    fails: list[str] = []
    ready = [roles.ready] if roles.ready else []

    def chk(name: str, ok: bool) -> None:
        if not ok:
            fails.append(name)

    R = "o/n"

    def st(assignees=(), labels=(), prs=(), state="OPEN", is_ready=True, blockers=()):
        return {
            "repo": R,
            "state": state,
            "assignees": list(assignees),
            "labels": (ready if is_ready else []) + list(labels),
            "linked_prs": [dict(p) for p in prs],
            "blocked_by": [dict(b) for b in blockers],
        }

    def dec(body, actor, state, association="COLLABORATOR"):
        return decide(body, actor, state, association, roles)

    chk("/claim is a command", command_of("/claim") == "/claim")
    chk(
        "leading whitespace and trailing text are fine",
        command_of("  \n/claim I'll take it") == "/claim",
    )
    chk("/release is a command", command_of("/release\nthanks") == "/release")
    chk("/unclaim is a command", command_of("/Unclaim") == "/unclaim")
    chk("/claimed is not", command_of("/claimed") is None)
    chk("a quoted command later is not", command_of("please /claim") is None)
    chk("an empty body is not", command_of("") is None and command_of(None) is None)
    chk("a non-command does nothing", dec("lgtm", "a", st()) == {"action": "none"})

    free = st(
        labels=["partition:p0"],
        prs=[
            {"number": 7, "state": "CLOSED", "repo": R},
            {"number": 8, "state": "MERGED", "repo": R},
        ],
    )
    chk("a free issue is claimed", dec("/claim", "a", free) == {"action": "assign", "login": "a"})

    for assoc in ("OWNER", "MEMBER", "COLLABORATOR"):
        chk(f"{assoc} may claim", dec("/claim", "a", st(), assoc)["action"] == "assign")
    for assoc in ("CONTRIBUTOR", "FIRST_TIME_CONTRIBUTOR", "FIRST_TIMER", "NONE", "MANNEQUIN"):
        d = dec("/claim", "a", st(), assoc)
        chk(
            f"{assoc} is refused, naming the association",
            d["action"] == "refuse"
            and d.get("reasons")
            == [
                "only a repository owner, member or collaborator may claim "
                f"(your association is {assoc})"
            ]
            and d["comment"].startswith("@a `/claim` refused"),
        )
    d = dec("/claim", "a", st(), "")
    chk(
        "an absent association refuses",
        d["action"] == "refuse" and "(your association is unknown)" in d["reasons"][0],
    )
    chk(
        "release does not read the association",
        dec("/release", "a", st(assignees=["a"]), "NONE")["action"] == "unassign",
    )

    d = dec("/claim", "a", st(state="CLOSED"))
    chk(
        "a closed issue refuses",
        d["action"] == "refuse" and d.get("reasons") == ["the issue is closed"],
    )
    d = dec("/claim", "a", {k: v for k, v in st().items() if k != "state"})
    chk(
        "an issue with no state refuses (fails closed)",
        d["action"] == "refuse" and d.get("reasons") == ["the issue is not open"],
    )
    chk(
        "release works on a closed issue",
        dec("/release", "a", st(assignees=["a"], state="CLOSED"))["action"] == "unassign",
    )

    if roles.ready:
        d = dec("/claim", "a", st(is_ready=False, labels=["partition:p1"]))
        chk(
            "an issue without the ready label refuses, naming it",
            d["action"] == "refuse" and d.get("reasons") == [f"it is not labelled `{roles.ready}`"],
        )
        chk(
            "the ready label matches ignoring case",
            dec("/claim", "a", st(is_ready=False, labels=[roles.ready.upper()]))["action"]
            == "assign",
        )

    d = dec("/claim", "a", st(assignees=["b"]))
    chk(
        "assigned to someone else refuses, naming them",
        d["action"] == "refuse"
        and d.get("reasons") == ["it is already assigned to @b"]
        and d["comment"].startswith("@a `/claim` refused"),
    )
    d = dec("/claim", "a", st(assignees=["a"]))
    chk(
        "assigned to the commenter refuses as already yours",
        d["action"] == "refuse" and "already assigned to you" in d.get("reasons", [""])[0],
    )

    for lab in roles.hold:
        d = dec("/claim", "a", st(labels=["partition:p0", lab]))
        chk(
            f"label {lab} refuses, naming it",
            d["action"] == "refuse"
            and d.get("reasons") == [f"it carries the label `{lab}`"]
            and f"`{lab}`" in d["comment"],
        )
    hold0 = roles.hold[0]
    chk(
        "a hold label matches ignoring case, as GitHub's names do",
        dec("/claim", "a", st(labels=[hold0.upper()]))["reasons"]
        == [f"it carries the label `{hold0.upper()}`"],
    )
    chk(
        "a longer label does not match",
        dec("/claim", "a", st(labels=[hold0 + "-x"]))["action"] == "assign",
    )

    d = dec(
        "/claim",
        "a",
        st(
            prs=[
                {"number": 7, "state": "CLOSED", "repo": R},
                {"number": 42, "state": "OPEN", "repo": R},
            ]
        ),
    )
    chk(
        "an open linked PR refuses, naming it",
        d["action"] == "refuse" and d.get("reasons") == ["it has an open linked pull request, #42"],
    )
    d = dec("/claim", "a", st(prs=[{"number": 3, "state": "OPEN", "repo": "x/y"}]))
    chk(
        "a PR in another repository is named with its repository",
        d.get("reasons") == ["it has an open linked pull request, x/y#3"],
    )

    blockers = [
        {"number": 5, "state": "CLOSED", "repo": R},
        {"number": 18, "state": "OPEN", "repo": R},
        {"number": 4, "state": "OPEN", "repo": "x/y"},
    ]
    d = dec("/claim", "a", st(blockers=blockers))
    if roles.open_blocker_holds:
        chk(
            "each open blocker refuses, named; a closed one does not",
            d["action"] == "refuse"
            and d.get("reasons")
            == ["it is blocked by #18, which is open", "it is blocked by x/y#4, which is open"]
            and "#18" in d["comment"]
            and "no open blocking issue" in d["comment"],
        )
    else:
        chk("without the role a blocker does not refuse", d["action"] == "assign")
    chk(
        "only closed blockers do not refuse",
        dec("/claim", "a", st(blockers=blockers[:1]))["action"] == "assign",
    )
    chk(
        "release ignores blockers",
        dec("/release", "a", st(assignees=["a"], blockers=blockers))["action"] == "unassign",
    )

    d = dec(
        "/claim",
        "a",
        st(
            assignees=["b", "c"],
            labels=list(roles.hold),
            prs=[{"number": 9, "state": "OPEN", "repo": R}],
            state="CLOSED",
            blockers=[{"number": 2, "state": "OPEN", "repo": R}],
        ),
        "NONE",
    )
    chk(
        "all reasons are listed",
        d.get("reasons")
        == [
            "only a repository owner, member or collaborator may claim "
            "(your association is NONE)",
            "the issue is closed",
            "it is already assigned to @b, @c",
            *[f"it carries the label `{h}`" for h in roles.hold],
            "it has an open linked pull request, #9",
            *(["it is blocked by #2, which is open"] if roles.open_blocker_holds else []),
        ],
    )

    chk(
        "release by the assignee unassigns",
        dec("/release", "a", st(assignees=["a", "b"])) == {"action": "unassign", "login": "a"},
    )
    chk(
        "unclaim is release",
        dec("/unclaim", "a", st(assignees=["a"])) == {"action": "unassign", "login": "a"},
    )
    chk(
        "release ignores labels and PRs",
        dec(
            "/release",
            "a",
            st(
                assignees=["a"],
                labels=list(roles.hold),
                prs=[{"number": 1, "state": "OPEN", "repo": R}],
            ),
        )["action"]
        == "unassign",
    )
    d = dec("/release", "a", st(assignees=["b"]))
    chk(
        "release by a non-assignee refuses, naming the assignee",
        d["action"] == "refuse"
        and d.get("reasons") == ["it is assigned to @b, not to you"]
        and d["comment"].startswith("@a `/release` refused"),
    )
    d = dec("/release", "a", st())
    chk("release with no assignee refuses", d.get("reasons") == ["it has no assignee"])

    chk("an accepted assignee posts nothing", assign_outcome("a", ["a"]) is None)
    chk("a dropped assignee is reported", "@a" in (assign_outcome("a", []) or ""))
    chk(
        "a claim that took names the session and the expiry",
        "@a (l4 agent 3)" in assigned_comment("a", "l4 agent 3")
        and f"{CLAIM_DAYS} days" in assigned_comment("a", ""),
    )

    node = {
        "state": "CLOSED",
        "assignees": {"nodes": [{"login": "b"}]},
        "labels": {"nodes": [{"name": "status:held"}]},
        "closedByPullRequestsReferences": {
            "nodes": [{"number": 5, "state": "OPEN", "repository": {"nameWithOwner": R}}]
        },
        "blockedBy": {
            "nodes": [{"number": 6, "state": "OPEN", "repository": {"nameWithOwner": "x/y"}}]
        },
    }
    chk(
        "parse_state reads the query's shape",
        parse_state(R, node)
        == {
            "repo": R,
            "state": "CLOSED",
            "assignees": ["b"],
            "labels": ["status:held"],
            "linked_prs": [{"number": 5, "state": "OPEN", "repo": R}],
            "blocked_by": [{"number": 6, "state": "OPEN", "repo": "x/y"}],
        },
    )
    chk(
        "the query asks for closed PRs and the fields parse_state reads",
        all(
            s in QUERY
            for s in (
                "includeClosedPrs:true",
                "closedByPullRequestsReferences",
                "blockedBy",
                "nameWithOwner",
                "assignees",
                "labels",
                "state",
            )
        ),
    )
    chk("`/claim l4 agent 3` names `l4 agent 3`", claim_name("/claim l4 agent 3") == "l4 agent 3")
    chk("a bare `/claim` names nobody", claim_name("/claim") == "" and claim_name("") == "")
    chk(
        "only the command's line is the name",
        claim_name("/claim  l4 agent 3 \nand a note") == "l4 agent 3",
    )
    chk(
        "`/release` and other text name nobody",
        claim_name("/release x") == "" and claim_name("hi /claim x") == "",
    )
    chk("the name is at most 64 characters", len(claim_name("/claim " + "x" * 99)) == OWNER_MAX)
    chk(
        "`/claim <name>` still decides on the command alone",
        dec("/claim l4 agent 3", "a", st(), "MEMBER") == {"action": "assign", "login": "a"},
    )
    import tempfile

    with tempfile.NamedTemporaryFile("r+", suffix=".out") as fh:
        old = os.environ.get("GITHUB_OUTPUT")
        os.environ["GITHUB_OUTPUT"] = fh.name
        try:
            report_outcome("assign", "l4 agent 3")
        finally:
            if old is None:
                del os.environ["GITHUB_OUTPUT"]
            else:
                os.environ["GITHUB_OUTPUT"] = old
        chk(
            "the outcome reaches $GITHUB_OUTPUT",
            fh.read() == "outcome=assign\nowner=l4 agent 3\n",
        )

    if fails:
        for f in fails:
            print(f"issue_claim self-test FAIL: {f}", file=sys.stderr)
        return 1
    if not quiet:
        print("issue_claim self-test OK")
    return 0


def main(argv: list[str]) -> int:
    import argparse

    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    g = p.add_mutually_exclusive_group(required=True)
    g.add_argument("--self-test", action="store_true")
    g.add_argument("--decide", metavar="STATE.json")
    g.add_argument("--run", action="store_true")
    p.add_argument("--repo")
    p.add_argument("--issue", type=int)
    p.add_argument("--comment-id", type=int)
    a = p.parse_args(argv)

    if a.self_test:
        return self_test()
    # Always, not only behind the flag: a claim bot whose rules are wrong
    # must not assign.
    if self_test(quiet=True):
        return 1
    if a.decide:
        with open(a.decide, encoding="utf-8") as f:
            doc = json.load(f)
        print(
            json.dumps(
                decide(doc["body"], doc["actor"], doc["state"], doc.get("association", "")),
                indent=2,
            )
        )
        return 0
    if not (a.repo and a.issue and a.comment_id):
        p.error("--run needs --repo, --issue and --comment-id")
    body = os.environ.get("COMMENT_BODY", "")
    actor = os.environ.get("COMMENT_AUTHOR", "")
    if not actor:
        p.error("COMMENT_AUTHOR is not set")
    return run(
        a.repo, a.issue, a.comment_id, body, actor, os.environ.get("COMMENT_ASSOCIATION", "")
    )


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
