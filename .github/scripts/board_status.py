# Copied from nano-ros scripts/ci/board-status.py at
# NEWSLabNTU/nano-ros@116679610978eebe923f72ff092f39dd51ecc988 (MIT OR
# Apache-2.0) and adapted: label names come from .github/dev-workflow.toml,
# Release is set only when a release role is named, and the board is given as
# --board OWNER/NUMBER, read through `repositoryOwner` and matched by its node
# id, as https://github.com/NEWSLabNTU/nano-ros/issues/6210 proposes. Adding
# items to a board of another owner is left to that issue. Replace this file
# with the shared tool when it lands.
"""Keep the work board's Status, Release and Owner true (board-status.yaml).

docs/design/work-management.md section 9.3 ties Status to checkpoints the
contributors already pass:

  | Event                                              | Status                   |
  | the item is added to the board                     | Todo                     |
  | `/claim` assigns it                                | In progress              |
  | a PR that closes it is opened, draft or not        | In review                |
  | a hold label is added (role `hold`)                | Held                     |
  | that label is removed                              | In progress if assigned, |
  |                                                    | otherwise Todo           |
  | the issue closes                                   | Done                     |

Every row is a function of the issue's CURRENT state, so this is a
reconciler, not an event handler: `want()` computes the Status (and the
Release, from the release role's label) from the state, and a run writes
only the fields that differ. Precedence, highest first: closed -> Done; a
hold label -> Held; an open linked pull request -> In review; an assignee ->
In progress; otherwise Todo.

The `issues` events reconcile their one issue at once; the 10-minute sweep
catches what no event here reports, such as a newly linked pull request.

Owner is not derived: it is the session name `/claim <name>` wrote
(issue_claim.py passes it to `--owner`). `/release` clears it.

An issue not on the board is left alone; nothing here adds items.

    board_status.py --board OWNER/NUMBER --issue N             reconcile one issue
    board_status.py --board OWNER/NUMBER --sweep               reconcile every item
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


def want(issue: dict, roles: dev_workflow.Roles | None = None) -> dict:
    """{"Status"[, "Release"]} for an issue {state, labels, assignees, open_prs}.

    Release is present only when the release role names a pattern: the
    value its label names, the highest of several, or None when no label
    does (the field is then cleared).
    """
    roles = roles or dev_workflow.load()
    labels = issue.get("labels", [])
    if issue.get("state") == "CLOSED":
        status = "Done"
    elif any(roles.is_hold(x) for x in labels):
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


def owner_value(text: str | None) -> str | None:
    """Return the Owner a `/claim` argument names: one line, trimmed, at most 64 chars."""
    if text is None:
        return None
    line = text.strip().splitlines()[0].strip() if text.strip() else ""
    return line[:OWNER_MAX]


def changes(
    item: dict, issue: dict, owner: str | None = None, roles: dev_workflow.Roles | None = None
) -> dict:
    """{field: new value} for one board item; a value None clears the field.

    `item` is the board's current {"Status", "Release", "Owner"}; `owner`
    is None to leave Owner alone, "" to clear it, or the name to write.
    """
    out = {}
    for k, v in want(issue, roles).items():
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
  labels(first: 50) { nodes { name } }
  assignees(first: 10) { nodes { login } }
  closedByPullRequestsReferences(first: 10) { nodes { state } }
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
        "labels": [x["name"] for x in node["labels"]["nodes"]],
        "assignees": [x["login"] for x in node["assignees"]["nodes"]],
        "open_prs": sum(
            1 for p in node["closedByPullRequestsReferences"]["nodes"] if p["state"] == "OPEN"
        ),
    }


def item_values(item: dict) -> dict:
    out = {"Status": None, "Release": None, "Owner": None}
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


def reconcile_one(repo: str, owner_login: str, number: int, n: int, owner: str | None) -> int:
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
    change = changes(item_values(it), issue_state(node), owner)
    print(f"board_status: #{n}: {change or 'already right'}")
    write(board["id"], it["id"], board_fields(board["fields"]["nodes"]), change)
    return 0


def sweep(repo: str, owner_login: str, number: int) -> int:
    cursor, n_items, n_changed = None, 0, 0
    while True:
        board = board_of(owner_login, number, cursor)
        fields = board_fields(board["fields"]["nodes"])
        for it in board["items"]["nodes"]:
            c = it.get("content") or {}
            if it["isArchived"] or "state" not in c or c["repository"]["nameWithOwner"] != repo:
                continue
            n_items += 1
            change = changes(item_values(it), issue_state(c))
            if change:
                n_changed += 1
                print(f"board_status: #{c['number']}: {change}")
                write(board["id"], it["id"], fields, change)
        if not board["items"]["pageInfo"]["hasNextPage"]:
            break
        cursor = board["items"]["pageInfo"]["endCursor"]
    print(f"board_status: swept {n_items} item(s), changed {n_changed}")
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
        base = {"state": "OPEN", "labels": [], "assignees": [], "open_prs": 0}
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
        elif a == "--sweep":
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
    if "--sweep" in flags:
        return sweep(repo, owner_login, number)
    return reconcile_one(
        repo, owner_login, number, int(opts["--issue"]), owner_value(opts.get("--owner"))
    )


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
