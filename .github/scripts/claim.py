"""Expire stale claims: claim-expiry.yaml, daily, with the GitHub CLI (gh) and GH_TOKEN.

  claim.py expire [--dry-run]

`/claim` itself is issue_claim.py. The daily job drops a claim the bot made
when it is CLAIM_DAYS old and no open pull request is linked to the issue
(`Closes #N`, or linked by hand), and comments why. Assignments made by
people are never touched. The issues it released are written to
$GITHUB_OUTPUT as `released=<numbers>`, so the board step clears their Owner.
"""

import argparse
import datetime
import json
import os
import subprocess
import sys

CLAIM_DAYS = 14
# The workflow token acts as this bot; REST reports "github-actions[bot]",
# GraphQL "github-actions".
BOT_LOGIN = "github-actions"


# --- decisions (no I/O) -------------------------------------------------------


def bot_login(login):
    """Return a login without the "[bot]" suffix REST adds to bots."""
    return login.removesuffix("[bot]")


def expired_claims(assignees, assigned_events, has_open_pr, now, days=CLAIM_DAYS):
    """Return the assignees whose claim expired.

    `assigned_events` holds {"assignee", "actor", "created_at"} (datetime) for
    the issue's assignment events. Only the latest event of each assignee
    counts, and only when the bot made it: a person's assignment never
    expires.
    """
    if has_open_pr:
        return []
    latest = {}
    for event in assigned_events:
        login = event["assignee"]
        if login not in latest or event["created_at"] > latest[login]["created_at"]:
            latest[login] = event
    limit = datetime.timedelta(days=days)
    expired = []
    for login in assignees:
        event = latest.get(login)
        if event is None or bot_login(event["actor"]) != BOT_LOGIN:
            continue
        if now - event["created_at"] >= limit:
            expired.append(login)
    return expired


# --- GitHub ------------------------------------------------------------------


def gh_api(path, method="GET", body=None):
    """Call the REST or GraphQL API through gh and return the parsed JSON."""
    cmd = ["gh", "api", "--method", method, path]
    if body is not None:
        cmd += ["--input", "-"]
    out = subprocess.run(
        cmd,
        input=json.dumps(body) if body is not None else None,
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return json.loads(out) if out.strip() else None


def post_comment(repo, number, message):
    gh_api(f"repos/{repo}/issues/{number}/comments", "POST", {"body": message})


ISSUES_QUERY = """
query($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    issues(states: OPEN, first: 50, after: $after) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number
        assignees(first: 20) { nodes { login } }
        closedByPullRequestsReferences(first: 10, includeClosedPrs: false) {
          nodes { state }
        }
        timelineItems(itemTypes: [ASSIGNED_EVENT], last: 50) {
          nodes {
            ... on AssignedEvent {
              createdAt
              actor { login }
              assignee { ... on User { login } }
            }
          }
        }
      }
    }
  }
}
"""


def open_assigned_issues(repo):
    """Yield the open issues that have an assignee, with their assignment events."""
    owner, name = repo.split("/")
    after = None
    while True:
        body = {"query": ISSUES_QUERY, "variables": {"owner": owner, "name": name, "after": after}}
        page = gh_api("graphql", "POST", body)["data"]["repository"]["issues"]
        for node in page["nodes"]:
            if node["assignees"]["nodes"]:
                yield node
        if not page["pageInfo"]["hasNextPage"]:
            return
        after = page["pageInfo"]["endCursor"]


def parse_time(text):
    return datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))


def handle_expiry(repo, dry_run):
    """Drop the claims that expired, with a comment on each issue."""
    now = datetime.datetime.now(datetime.timezone.utc)
    released = []
    for issue in open_assigned_issues(repo):
        assignees = [user["login"] for user in issue["assignees"]["nodes"]]
        prs = issue["closedByPullRequestsReferences"]["nodes"]
        has_open_pr = any(pr["state"] == "OPEN" for pr in prs)
        events = [
            {
                "assignee": event["assignee"]["login"],
                "actor": event["actor"]["login"] if event["actor"] else "",
                "created_at": parse_time(event["createdAt"]),
            }
            for event in issue["timelineItems"]["nodes"]
            if event.get("assignee") and event["assignee"].get("login")
        ]
        for login in expired_claims(assignees, events, has_open_pr, now):
            number = issue["number"]
            print(f"#{number}: claim of @{login} expired" + (" (dry run)" if dry_run else ""))
            if dry_run:
                continue
            gh_api(f"repos/{repo}/issues/{number}/assignees", "DELETE", {"assignees": [login]})
            released.append(number)
            post_comment(
                repo,
                number,
                f"@{login}, this claim expired: {CLAIM_DAYS} days passed without an open pull "
                "request linked to this issue. Comment `/claim` to take it again.",
            )
    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a", encoding="utf-8") as f:
            f.write(f"released={' '.join(str(n) for n in sorted(set(released)))}\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="mode", required=True)
    expire = sub.add_parser("expire", help="drop expired claims")
    expire.add_argument("--dry-run", action="store_true", help="only print what would change")
    args = parser.parse_args()

    repo = os.environ["GITHUB_REPOSITORY"]
    handle_expiry(repo, args.dry_run)
    return 0


if __name__ == "__main__":
    sys.exit(main())
