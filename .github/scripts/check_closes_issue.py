"""Check that a feat or fix pull request closes an issue.

Reads the pull request's title and body from the environment (TITLE, BODY).
A pull request whose Conventional Commit type is `feat` or `fix` passes only
when its body has a GitHub closing keyword followed by an issue: `#N`,
`OWNER/NAME#N` or the issue's URL. The keywords are those GitHub links on:
close, closes, closed, fix, fixes, fixed, resolve, resolves, resolved, in any
case, optionally followed by a colon. Text inside HTML comments does not
count. Every other type passes.
"""

from __future__ import annotations

import os
import re
import sys

NEEDS_ISSUE = ("feat", "fix")

TYPE = re.compile(r"^\s*(?P<type>[A-Za-z]+)(\([^)]*\))?!?:")
COMMENT = re.compile(r"<!--.*?(-->|\Z)", re.DOTALL)
CLOSING = re.compile(
    r"(?<![\w-])(close[sd]?|fix(e[sd])?|resolve[sd]?):?\s+"
    r"(#\d+|[\w.-]+/[\w.-]+#\d+|https://github\.com/[\w.-]+/[\w.-]+/issues/\d+)(?![\w/])",
    re.IGNORECASE,
)


def commit_type(title: str) -> str | None:
    """Return the Conventional Commit type of a title, lower-cased, or None."""
    m = TYPE.match(title or "")
    return m.group("type").lower() if m else None


def closed_issues(body: str) -> list[str]:
    """Return the issue references the body closes, in order."""
    visible = COMMENT.sub("", body or "")
    return [m.group(3) for m in CLOSING.finditer(visible)]


def check(title: str, body: str) -> str | None:
    """None when the pull request passes; otherwise the reason it fails."""
    kind = commit_type(title)
    if kind not in NEEDS_ISSUE:
        return None
    if closed_issues(body):
        return None
    return (
        f"a `{kind}` pull request must close an issue: add `Closes #<number>` "
        "(or fixes, resolves, ...) to its description"
    )


def main() -> int:
    title = os.environ.get("TITLE", "")
    body = os.environ.get("BODY", "")
    reason = check(title, body)
    if reason:
        print(f"::error::{reason}")
        print("See CONTRIBUTING.md, Opening a pull request.")
        return 1
    refs = closed_issues(body)
    kind = commit_type(title)
    if kind in NEEDS_ISSUE:
        print(f"closes-issue: `{kind}` pull request closes {', '.join(refs)}")
    else:
        print(f"closes-issue: type `{kind}` does not need an issue")
    return 0


if __name__ == "__main__":
    sys.exit(main())
