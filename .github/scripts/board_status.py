# Copied from nano-ros scripts/ci/board-status.py at
# NEWSLabNTU/nano-ros@116679610978eebe923f72ff092f39dd51ecc988 (MIT OR
# Apache-2.0) and adapted: label names come from .github/dev-workflow.toml,
# Release is set only when a release role is named, and the board is given as
# --board OWNER/NUMBER, read through `repositoryOwner` and matched by its node
# id, as https://github.com/NEWSLabNTU/nano-ros/issues/6210 proposes. Adding
# items to a board of another owner is left to that issue. Kind and Severity
# (kind_of(), derived()), an open blocker as Held and --dry-run are this
# repository's additions. Replace
# this file with the shared tool when it lands.
"""Keep the work board's Status, Release, Kind, Severity and Owner true (board-status.yaml).

docs/design/work-management.md section 9.3 ties Status to checkpoints the
contributors already pass:

  | Event                                              | Status                   |
  | the item is added to the board                     | Todo                     |
  | `/claim` assigns it                                | In progress              |
  | a PR that closes it is opened, draft or not        | In review                |
  | a hold label is added (role `hold`)                | Held                     |
  | an open issue blocks it (`open_blocker_holds`)     | Held                     |
  | that label is removed                              | In progress if assigned, |
  |                                                    | otherwise Todo           |
  | the issue closes                                   | Done                     |

Every row is a function of the issue's CURRENT state, so this is a
reconciler, not an event handler: `want()` computes the Status (and the
Release, from the release role's label) from the state, and a run writes
only the fields that differ. Precedence, highest first: closed -> Done; a
hold label, or an open blocking issue when `open_blocker_holds` is on ->
Held; an open linked pull request -> In review; an assignee -> In progress;
otherwise Todo. A blocker that closes is caught by the sweep.

The `issues` events reconcile their one issue at once; the 10-minute sweep
catches what no event here reports, such as a newly linked pull request.

Kind and Severity are written only when the board has those fields. Kind,
first match: an issue with sub-issues -> Tracking; issue type Bug -> Bug; a
title starting "Demo " -> Demo; issue type Task -> Task; issue type Feature ->
Work item; otherwise Discussion. Severity is the role `severity`'s value for
the issue's labels; an issue with none of them keeps its Severity.

Owner is not derived: it is the session name `/claim <name>` wrote
(issue_claim.py passes it to `--owner`). `/release` clears it.

An issue not on the board is left alone; nothing here adds items.

    board_status.py --board OWNER/NUMBER --issue N             reconcile one issue
    board_status.py --board OWNER/NUMBER --sweep               reconcile every item
    board_status.py --board OWNER/NUMBER --sweep --dry-run     print, write nothing
    board_status.py --board OWNER/NUMBER --issue N --owner "l4 agent 3"
    board_status.py --board OWNER/NUMBER --issue N --owner ""  clear Owner
    board_status.py --self-test
    (--repo OWNER/NAME, default $GITHUB_REPOSITORY; the token is
     $BOARD_GH_TOKEN, minted from the board App)

With no --board (or "/" alone: the repository variables are unset) it prints
that the board is not configured and exits 0. With a board, a missing token
or a failed write is an error.
"""

from __future__ import annotations

import os
import sys

from board_gql import board_gql
import dev_workflow

OWNER_MAX = 64
DERIVED = ("Kind", "Severity")
KIND_OF_TYPE = {"Bug": "Bug", "Task": "Task", "Feature": "Work item"}
DEMO_PREFIX = "Demo "


def want(issue: dict, roles: dev_workflow.Roles | None = None) -> dict:
    """{"Status"[, "Release"]} for an issue {state, labels, assignees, open_prs, open_blockers}.

    Release is present only when the release role names a pattern: the
    value its label names, the highest of several, or None when no label
    does (the field is then cleared).
    """
    roles = roles or dev_workflow.load()
    labels = issue.get("labels", [])
    if issue.get("state") == "CLOSED":
        status = "Done"
    elif any(roles.is_hold(x) for x in labels) or (
        roles.open_blocker_holds and issue.get("open_blockers")
    ):
        status = "Held"
    elif issue.get("open_prs"):
        status = "In review"
    elif issue.get("assignees"):
        status = "In progress"
    else:
        status = "Todo"
    if not roles.release:
        return {"Status": status}
    return {"Status": status, "Release": roles.release_of(labels)}


def kind_of(issue: dict) -> str:
    """Return the board's Kind for an issue {sub_issues, issue_type, title}."""
    if issue.get("sub_issues"):
        return "Tracking"
    t = issue.get("issue_type")
    if t == "Bug":
        return "Bug"
    if (issue.get("title") or "").startswith(DEMO_PREFIX):
        return "Demo"
    return KIND_OF_TYPE.get(t, "Discussion")


def derived(issue: dict, roles: dev_workflow.Roles) -> dict:
    """{"Kind"[, "Severity"]}; Severity only when a `severity` label names one."""
    out = {"Kind": kind_of(issue)}
    severity = roles.severity_of(issue.get("labels", []))
    if severity is not None:
        out["Severity"] = severity
    return out


def owner_value(text: str | None) -> str | None:
    """Return the Owner a `/claim` argument names: one line, trimmed, at most 64 chars."""
    if text is None:
        return None
    line = text.strip().splitlines()[0].strip() if text.strip() else ""
    return line[:OWNER_MAX]


def changes(
    item: dict,
    issue: dict,
    owner: str | None = None,
    roles: dev_workflow.Roles | None = None,
    board_has: frozenset = frozenset(),
) -> dict:
    """{field: new value} for one board item; a value None clears the field.

    `item` is the board's current {"Status", "Release", "Owner", ...}; `owner`
    is None to leave Owner alone, "" to clear it, or the name to write.
    `board_has` names the fields of DERIVED the board has; only those are
    written.
    """
    roles = roles or dev_workflow.load()
    out = {}
    wanted = want(issue, roles)
    wanted.update({k: v for k, v in derived(issue, roles).items() if k in board_has})
    for k, v in wanted.items():
        if item.get(k) != v:
            out[k] = v
    if owner is not None:
        new = owner or None
        if item.get("Owner") != new:
            out["Owner"] = new
    return out


# --------------------------------------------------------------- GitHub

ISSUE_FIELDS = """
  state
  title
  issueType { name }
  subIssuesSummary { total }
  labels(first: 50) { nodes { name } }
  assignees(first: 10) { nodes { login } }
  closedByPullRequestsReferences(first: 10) { nodes { state } }
  blockedBy(first: 20) { nodes { state } }
"""

BOARD = """
query($owner: String!, $number: Int!, $cursor: String) {
  repositoryOwner(login: $owner) {
    ... on ProjectV2Owner {
    projectV2(number: $number) {
      id
      fields(first: 50) {
        nodes {
          ... on ProjectV2FieldCommon { id name dataType }
          ... on ProjectV2SingleSelectField { options { id name } }
        }
      }
      items(first: 100, after: $cursor) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id isArchived
          content { ... on Issue { number repository { nameWithOwner } %s } }
          fieldValues(first: 30) {
            nodes {
              ... on ProjectV2ItemFieldSingleSelectValue { name field { ... on ProjectV2FieldCommon { name } } }
              ... on ProjectV2ItemFieldTextValue { text field { ... on ProjectV2FieldCommon { name } } }
            }
          }
        }
      }
    }
    }
  }
}
""" % ISSUE_FIELDS

ONE = """
query($owner: String!, $name: String!, $n: Int!) {
  repository(owner: $owner, name: $name) {
    issue(number: $n) {
      %s
      projectItems(first: 20) {
        nodes {
          id isArchived project { id }
          fieldValues(first: 30) {
            nodes {
              ... on ProjectV2ItemFieldSingleSelectValue { name field { ... on ProjectV2FieldCommon { name } } }
              ... on ProjectV2ItemFieldTextValue { text field { ... on ProjectV2FieldCommon { name } } }
            }
          }
        }
      }
    }
  }
}
""" % ISSUE_FIELDS


def gql(query: str, **variables) -> dict:
    return board_gql("board_status", query, os.environ.get("BOARD_GH_TOKEN", ""), **variables)


def issue_state(node: dict) -> dict:
    return {
        "state": node["state"],
        "title": node.get("title") or "",
        "issue_type": (node.get("issueType") or {}).get("name"),
        "sub_issues": (node.get("subIssuesSummary") or {}).get("total", 0),
        "labels": [x["name"] for x in node["labels"]["nodes"]],
        "assignees": [x["login"] for x in node["assignees"]["nodes"]],
        "open_prs": sum(
            1 for p in node["closedByPullRequestsReferences"]["nodes"] if p["state"] == "OPEN"
        ),
        "open_blockers": sum(
            1 for b in (node.get("blockedBy") or {}).get("nodes", []) if b["state"] == "OPEN"
        ),
    }


def item_values(item: dict) -> dict:
    out = {"Status": None, "Release": None, "Owner": None, "Kind": None, "Severity": None}
    for v in item["fieldValues"]["nodes"]:
        name = ((v or {}).get("field") or {}).get("name")
        if name in out:
            out[name] = v.get("name", v.get("text"))
    return out


def board_fields(fields: list[dict]) -> dict:
    return {
        f["name"]: {
            "id": f["id"],
            "type": f["dataType"],
            "options": {o["name"]: o["id"] for o in f.get("options") or []},
        }
        for f in fields
        if f.get("name")
    }


def write(project: str, item: str, fields: dict, change: dict) -> None:
    for name, value in change.items():
        f = fields.get(name)
        if f is None:
            raise SystemExit(
                f"board_status: the board has no field {name!r} "
                f"(docs/design/work-management.md section 9.4)"
            )
        if value is None:
            gql(
                """mutation($p: ID!, $i: ID!, $f: ID!) { clearProjectV2ItemFieldValue(
                  input: {projectId: $p, itemId: $i, fieldId: $f}) { clientMutationId } }""",
                p=project,
                i=item,
                f=f["id"],
            )
            continue
        if f["type"] == "SINGLE_SELECT":
            opt = f["options"].get(value)
            if opt is None:
                raise SystemExit(
                    f"board_status: field {name!r} has no option {value!r}; add it "
                    f"on the board (a new release needs its option)"
                )
            val = {"singleSelectOptionId": opt}
        else:
            val = {"text": value}
        gql(
            """mutation($p: ID!, $i: ID!, $f: ID!, $v: ProjectV2FieldValue!) {
              updateProjectV2ItemFieldValue(input: {projectId: $p, itemId: $i, fieldId: $f,
                value: $v}) { clientMutationId } }""",
            p=project,
            i=item,
            f=f["id"],
            v=val,
        )


def board_of(owner_login: str, number: int, cursor: str | None = None) -> dict:
    """Return the board, by owner and number; SystemExit when it cannot be read."""
    node = gql(BOARD, owner=owner_login, number=number, cursor=cursor).get("repositoryOwner")
    board = (node or {}).get("projectV2")
    if board is None:
        raise SystemExit(
            f"board_status: board {owner_login}/{number} not found, or the " f"token cannot read it"
        )
    return board


def reconcile_one(
    repo: str, owner_login: str, number: int, n: int, owner: str | None, dry_run: bool = False
) -> int:
    o, name = repo.split("/", 1)
    board = board_of(owner_login, number)
    node = gql(ONE, owner=o, name=name, n=n)["repository"]["issue"]
    items = [
        it
        for it in node["projectItems"]["nodes"]
        if not it["isArchived"] and it["project"]["id"] == board["id"]
    ]
    if not items:
        print(f"board_status: #{n} is not on the board; nothing to do")
        return 0
    it = items[0]
    fields = board_fields(board["fields"]["nodes"])
    change = changes(item_values(it), issue_state(node), owner, board_has=frozenset(fields))
    print(f"board_status: #{n}: {change or 'already right'}")
    if not dry_run:
        write(board["id"], it["id"], fields, change)
    return 0


def sweep(repo: str, owner_login: str, number: int, dry_run: bool = False) -> int:
    cursor, n_items, n_changed = None, 0, 0
    while True:
        board = board_of(owner_login, number, cursor)
        fields = board_fields(board["fields"]["nodes"])
        for it in board["items"]["nodes"]:
            c = it.get("content") or {}
            if it["isArchived"] or "state" not in c or c["repository"]["nameWithOwner"] != repo:
                continue
            n_items += 1
            change = changes(item_values(it), issue_state(c), board_has=frozenset(fields))
            if change:
                n_changed += 1
                print(f"board_status: #{c['number']}: {change}")
                if not dry_run:
                    write(board["id"], it["id"], fields, change)
        if not board["items"]["pageInfo"]["hasNextPage"]:
            break
        cursor = board["items"]["pageInfo"]["endCursor"]
    verb = "would change" if dry_run else "changed"
    print(f"board_status: swept {n_items} item(s), {verb} {n_changed}")
    return 0


# --------------------------------------------------------------- self-test


def self_test(roles: dev_workflow.Roles | None = None, quiet: bool = False) -> int:
    """Check the Status table, with this repository's roles.

    `roles` replaces them: the unit test passes the nano-ros defaults, as
    #6210 proposes.
    """
    roles = roles or dev_workflow.load()
    hold0 = roles.hold[0]

    def st(**kw):
        base = {"state": "OPEN", "labels": [], "assignees": [], "open_prs": 0, "open_blockers": 0}
        base.update(kw)
        return base

    def w(issue):
        return want(issue, roles)

    def ch(item, issue, owner=None):
        return changes(item, issue, owner, roles)

    todo = {"Status": "Todo", "Release": None, "Owner": None}
    checks = [
        ("added to the board: Todo", w(st())["Status"] == "Todo"),
        ("/claim assigns it: In progress", w(st(assignees=["a"]))["Status"] == "In progress"),
        (
            "a PR that closes it is open: In review",
            w(st(assignees=["a"], open_prs=1))["Status"] == "In review",
        ),
        (
            "an unassigned item with an open PR is In review too",
            w(st(open_prs=1))["Status"] == "In review",
        ),
        (
            "each hold label: Held, whatever else holds",
            all(
                w(st(labels=[h], assignees=["a"], open_prs=1))["Status"] == "Held"
                for h in roles.hold
            ),
        ),
        (
            "a hold label matches case-insensitively",
            w(st(labels=[hold0.swapcase()]))["Status"] == "Held",
        ),
        (
            "the label removed: In progress if assigned, else Todo",
            w(st(assignees=["a"]))["Status"] == "In progress" and w(st())["Status"] == "Todo",
        ),
        (
            "closed: Done, over a hold label and an open PR",
            w(st(state="CLOSED", labels=[hold0], open_prs=1))["Status"] == "Done",
        ),
        (
            "an open blocker: Held only with the role open_blocker_holds",
            w(st(open_blockers=1, assignees=["a"], open_prs=1))["Status"]
            == ("Held" if roles.open_blocker_holds else "In review"),
        ),
        (
            "closed: Done, over an open blocker",
            w(st(state="CLOSED", open_blockers=1))["Status"] == "Done",
        ),
        (
            "issue_state counts the open blockers only",
            issue_state(
                {
                    "state": "OPEN",
                    "labels": {"nodes": []},
                    "assignees": {"nodes": []},
                    "closedByPullRequestsReferences": {"nodes": []},
                    "blockedBy": {"nodes": [{"state": "OPEN"}, {"state": "CLOSED"}]},
                }
            )["open_blockers"]
            == 1
            and "blockedBy" in ISSUE_FIELDS,
        ),
        (
            "a label that is not a hold does not hold",
            w(st(labels=[hold0 + "-x", "status:ready"]))["Status"] == "Todo",
        ),
        ("an item already right changes nothing", ch(todo, st()) == {}),
        (
            "only the differing field is written",
            ch(todo, st(assignees=["a"])) == {"Status": "In progress"},
        ),
        (
            "/claim l4 agent 3 sets Owner and Status together",
            ch(todo, st(assignees=["a"]), owner_value("l4 agent 3"))
            == {"Status": "In progress", "Owner": "l4 agent 3"},
        ),
        (
            "/release clears Owner and restores Todo",
            ch({"Status": "In progress", "Release": None, "Owner": "l4 agent 3"}, st(), "")
            == {"Status": "Todo", "Owner": None},
        ),
        (
            "Owner is left alone when not given",
            "Owner" not in ch({"Status": "Todo", "Release": None, "Owner": "x"}, st()),
        ),
        (
            "the Owner text is one trimmed line, at most 64 chars",
            owner_value("  l4 agent 3 \nmore") == "l4 agent 3"
            and len(owner_value("x" * 99)) == 64
            and owner_value("") == ""
            and owner_value(None) is None,
        ),
        (
            "--board OWNER/NUMBER parses; an unset pair is no board",
            board_arg("example-org/7") == ("example-org", 7)
            and board_arg("/") is None
            and board_arg("") is None
            and board_arg(None) is None,
        ),
    ]
    both = frozenset(DERIVED)
    checks += [
        (
            "an issue with sub-issues is Tracking",
            kind_of(st(sub_issues=3, issue_type="Feature")) == "Tracking",
        ),
        (
            "issue type Bug is Bug, even titled Demo",
            kind_of(st(issue_type="Bug", title="Demo D1")) == "Bug",
        ),
        (
            "a title starting 'Demo ' is Demo",
            kind_of(st(issue_type="Task", title="Demo D2: x")) == "Demo",
        ),
        ("issue type Task is Task", kind_of(st(issue_type="Task", title="WP1: x")) == "Task"),
        ("issue type Feature is Work item", kind_of(st(issue_type="Feature")) == "Work item"),
        ("no issue type is Discussion", kind_of(st(title="WG discussion")) == "Discussion"),
        ("'Demolish' is not a demo", kind_of(st(title="Demolish x")) == "Discussion"),
        (
            "Kind is written only when the board has it",
            "Kind" not in ch(todo, st(issue_type="Bug"))
            and changes(todo, st(issue_type="Bug"), roles=roles, board_has=both)["Kind"] == "Bug",
        ),
        (
            "a Kind already right changes nothing",
            changes({**todo, "Kind": "Discussion"}, st(), roles=roles, board_has=both) == {},
        ),
    ]
    if roles.severity:
        (top_label, top), (low_label, low) = roles.severity[0], roles.severity[-1]
        checks += [
            (
                "the first severity label wins, whatever the order",
                derived(st(labels=[low_label, top_label]), roles)["Severity"] == top,
            ),
            (
                "Severity follows the label",
                changes(todo, st(labels=[low_label]), roles=roles, board_has=both)
                == {"Kind": "Discussion", "Severity": low},
            ),
            (
                "no severity label leaves Severity alone",
                changes(
                    {**todo, "Kind": "Discussion", "Severity": top},
                    st(),
                    roles=roles,
                    board_has=both,
                )
                == {},
            ),
        ]
    else:
        checks += [
            (
                "no severity role: Severity is never written",
                "Severity"
                not in changes(todo, st(labels=["partition:p0"]), roles=roles, board_has=both),
            ),
        ]
    if roles.release:
        checks += [
            (
                "Release follows the release label, the highest of several",
                w(st(labels=["R-nros13", "R-blocker", "R-nros14"])).get("Release") == "nros14",
            ),
            (
                "no release label: Release cleared",
                "Release" in w(st(labels=["R-blocker"])) and w(st())["Release"] is None,
            ),
        ]
    else:
        checks += [
            (
                "no release role: Release is never written",
                "Release" not in w(st(labels=["R-nros14"]))
                and ch({"Status": "Todo", "Release": "x", "Owner": None}, st()) == {},
            ),
        ]
    bad = [n for n, ok in checks if not ok]
    for n, ok in checks:
        if not (quiet and ok):
            print(f"  {'ok  ' if ok else 'FAIL'} {n}")
    if bad:
        print(f"board_status self-test: FAILED ({len(bad)})")
        return 1
    if not quiet:
        print(f"board_status self-test: OK ({len(checks)} checks)")
    return 0


def board_arg(text: str | None) -> tuple[str, int] | None:
    """(owner, number) of `--board OWNER/NUMBER`, or None when either is empty."""
    owner, _, number = (text or "").partition("/")
    if not owner or not number:
        return None
    if not number.isdigit():
        raise SystemExit(f"board_status: --board takes OWNER/NUMBER, got {text!r}")
    return owner, int(number)


def main(argv: list[str]) -> int:
    if argv[:1] == ["--self-test"]:
        return self_test()
    if self_test(quiet=True) != 0:
        return 1
    opts, flags, it = {}, set(), iter(argv)
    for a in it:
        if a in ("--repo", "--issue", "--owner", "--board"):
            opts[a] = next(it, None)
            if opts[a] is None:
                print(__doc__, file=sys.stderr)
                return 2
        elif a in ("--sweep", "--dry-run"):
            flags.add(a)
        else:
            print(__doc__, file=sys.stderr)
            return 2
    if ("--sweep" in flags) == ("--issue" in opts):
        print("board_status: give exactly one of --sweep and --issue N", file=sys.stderr)
        return 2
    repo = opts.get("--repo") or os.environ.get("GITHUB_REPOSITORY", "")
    board = board_arg(opts.get("--board"))
    if board is None:
        print(
            "board_status: no board is configured (L4SI_BOARD_OWNER and L4SI_BOARD_NUMBER); "
            "nothing to do"
        )
        return 0
    if not os.environ.get("BOARD_GH_TOKEN"):
        print("board_status: a board is named but BOARD_GH_TOKEN is not set", file=sys.stderr)
        return 1
    if "/" not in repo:
        print("board_status: --repo OWNER/NAME (or GITHUB_REPOSITORY) is required", file=sys.stderr)
        return 2
    owner_login, number = board
    dry_run = "--dry-run" in flags
    if "--sweep" in flags:
        return sweep(repo, owner_login, number, dry_run)
    return reconcile_one(
        repo, owner_login, number, int(opts["--issue"]), owner_value(opts.get("--owner")), dry_run
    )


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
