# Maintainer and operator guide

What maintainers, and operators who run coding agents, do beyond
[CONTRIBUTING.md](../CONTRIBUTING.md), which applies to them as well. The
reasons are in [design/work-management.md](design/work-management.md); the
one-time administrator settings are in
[ci/repository-setup.md](ci/repository-setup.md).

## Triage

An issue opened by someone without write access, with no `component:`
label, gets `status:needs-triage`
([`needs-triage.yaml`](../.github/workflows/needs-triage.yaml)). Work the
queue with `gh issue list --label status:needs-triage`:

1. Reply first: thank the reporter, ask for what is missing.
2. Add the `component:` label, check the issue type (`Feature`, `Task`,
   `Bug`) and set the parent: the work package's tracking issue
   ([docs/MILESTONES.md](MILESTONES.md)).
3. Remove `status:needs-triage`.

A question or an idea filed as an issue goes to Discussions; an issue that
will not be worked on is closed as "not planned"
([work-management.md](design/work-management.md) sections 4.1 and 9.2).

## Making an issue ready

- Set `status:ready` only when the issue names its acceptance tests and its
  design references (sections of `design/RFC_L4_SafetyIslandDesign`, tag
  `v1.0`, and of the plan). Ready issues are the only ones that can be
  claimed.
- Record a wait on another issue as an issue dependency ("blocked by" under
  Relationships); `status:blocked` marks any other wait, such as a decision
  or an outside party, and `status:held` pauses an issue. All three stop
  `/claim`.
- `tag:good-first-issue` marks an entry point; keep a few open.
- An outside contributor who asks to take an issue gets the Triage role
  (Settings > Collaborators and teams); they can then `/claim` it. Write and
  Maintain stay with the core team.

## Outside pull requests

- `auto-arm` and `pr-labeler` skip a pull request from a fork (its token is
  read-only). Label it by hand, and once a code owner approved it, arm it:
  `gh pr merge --auto --squash <number>`.
- `run:integration` runs the integration lane only for a branch in this
  repository; a fork's pull request runs it in the merge queue.

## Operators and coding agents

An operator is the human who runs one or more agent sessions and answers for
their output. The rules of [CONTRIBUTING.md](../CONTRIBUTING.md), section
"Contributing with AI tools", apply; agents read [CLAUDE.md](../CLAUDE.md).

- **Claims.** Claim for a session with `/claim <session name>`; the bot's
  reply names the session, and it goes to the board's Owner field when a
  board is used. `/release` clears it.
- **What an agent may post.** An agent pushes branches, may open a pull
  request as a draft, and may post `/claim <session name>` and `/release`
  from the operator's account. It never marks a pull request ready and never
  arms auto-merge. Issues, other comments and reviews it drafts are reviewed
  by the operator before they are posted.
- **Before ready.** Read the diff, run a clean-context review, check the
  acceptance mapping and the "AI usage" statement the agent drafted, and edit
  it as yours.
- **Sign-off.** Agents never sign off as themselves. Sign off the agent's
  commits at your first approval of the diff, before you mark the pull
  request ready (or have the agent add your sign-off on your instruction).
  That rebase is the only force-push after your own review; once anyone else
  reviews, add commits.
- **Cap.** At most 5 ready pull requests per operator at a time; further work
  stays as drafts or local branches. Auto-arm enforces it: it does not arm a
  pull request whose author has more than 5 open non-draft pull requests
  here, counting it, and says so in a comment. Bulk work runs only as sub-issues of a
  tracking issue the maintainers agreed on.

## Work board (optional)

The project may keep a GitHub Projects board with Status, Owner, Kind and
Severity. When the repository variables of
[work-management.md](design/work-management.md) section 9.4 are set,
[`board-status.yaml`](../.github/workflows/board-status.yaml) keeps those
fields a function of each issue's state (section 9.3); until then every
board step is skipped.

## Labels

[`.github/labels.yaml`](../.github/labels.yaml) is the list. After a change
to it merges, apply it with
[`sync_labels.py`](../.github/scripts/sync_labels.py), dry run first
([ci/repository-setup.md](ci/repository-setup.md) section 3):

```bash
python3 .github/scripts/sync_labels.py           # dry run
python3 .github/scripts/sync_labels.py --apply
```

`type:` labels are for pull requests only (the path labeler and
dependabot); issues carry their kind as the issue type. `run:integration` is
applied by maintainers.

## Rulesets

Two rulesets protect `main`, kept as files and applied by an administrator
([ci/repository-setup.md](ci/repository-setup.md) section 2):

| Ruleset                                                                    | Rules                                                                                                                                                                | Bypass                           |
| :------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------- |
| `main` ([`main.json`](../.github/rulesets/main.json))                      | Pull request required; merge queue (squash, all-green grouping, up to 5); required status checks; linear history; no force push or deletion; review threads resolved | nobody                           |
| `main-review` ([`main-review.json`](../.github/rulesets/main-review.json)) | One approving review from a code owner; stale approvals dismissed on push                                                                                            | Maintain role, for pull requests |

The files are the source: change a ruleset by a pull request to its file,
then apply it.

## Workflows

| Workflow                                                                                                                                         | Runs                                                                        | Does                                                                                                                                                             |
| :----------------------------------------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [gate](../.github/workflows/gate.yaml)                                                                                                           | Pull requests, the merge queue, pushes to `main`                            | Every code check; a required status check ([CONTRIBUTING.md](../CONTRIBUTING.md))                                                                                |
| [safety-review](../.github/workflows/safety-review.yaml)                                                                                         | Pull requests, reviews, the merge queue                                     | Reports whether a change to a [safety-core path](../.github/safety-core.toml) has an assigned reviewer's approval; advisory while the project has one maintainer |
| [integration](../.github/workflows/integration.yaml)                                                                                             | By hand, nightly, the merge queue, pull requests labelled `run:integration` | Autoware + island + scenario world bridge on a self-hosted runner ([testing.md](testing.md))                                                                     |
| [auto-arm](../.github/workflows/auto-arm.yaml)                                                                                                   | A pull request opened, reopened or marked ready                             | Arms auto-merge (squash) for a maintainer's pull request                                                                                                         |
| [claim](../.github/workflows/claim.yaml), [claim-expiry](../.github/workflows/claim-expiry.yaml)                                                 | `/claim`, `/release` and `/unclaim` comments; daily                         | Assigns a ready issue to the commenter; drops claims idle for 14 days                                                                                            |
| [needs-triage](../.github/workflows/needs-triage.yaml)                                                                                           | An issue opened                                                             | Adds `status:needs-triage` to an issue from someone without write access and with no `component:` label                                                          |
| [board-status](../.github/workflows/board-status.yaml)                                                                                           | Issue events, every 10 minutes, by hand                                     | Keeps the optional work board's fields; skipped until the board is set up                                                                                        |
| [pr-labeler](../.github/workflows/pr-labeler.yaml)                                                                                               | Pull requests                                                               | Labels by path ([labeler.yaml](../.github/labeler.yaml))                                                                                                         |
| [sync-files](../.github/workflows/sync-files.yaml), [update-codeowners-from-packages](../.github/workflows/update-codeowners-from-packages.yaml) | Daily, once the App secrets are set                                         | Autoware's shared files; CODEOWNERS from `package.xml`                                                                                                           |

## Sync App

`sync-files` and `update-codeowners-from-packages` open their pull requests
with the Autoware bot App's token and skip until the organization makes its
`APP_ID` and `PRIVATE_KEY` secrets available here
([ci/repository-setup.md](ci/repository-setup.md) section 4). Their pull
requests carry `tag:bot` and wait for a code owner's approval.
