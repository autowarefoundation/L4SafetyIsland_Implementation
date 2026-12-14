# Contributing

This repository follows the
[Autoware contribution guidelines](https://autowarefoundation.github.io/autoware-documentation/main/contributing/).
This page lists what is specific to it. The conventions behind it are in
[docs/design/implementation-conventions.md](docs/design/implementation-conventions.md).

## Pull request flow

1. Pick an issue labelled `status:ready` and claim it with a `/claim`
   comment (below), or open one with an issue form and agree on the approach
   there. Questions and ideas go to
   [Discussions](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/discussions).
2. Fork the repository and branch from `main`. Start the branch name with the
   issue number, for example `16-msgs-hpc-link`.
3. Make the change in small commits, each signed off (below).
4. Run the fast lane locally ([docs/testing.md](docs/testing.md)).
5. Open a pull request with the template filled in and `Closes #<number>` in
   its description. Open it as a draft until it is ready for review.
6. Mark it ready for review. A maintainer's pull request is armed for
   auto-merge at once; an outside pull request needs one approval from a code
   owner, and a maintainer then arms it. A pull request that touches the
   safety core also needs an approving review from an assigned reviewer
   (Review, below). The merge queue runs the gate on the pull request merged
   with `main` and squash-merges it if the gate passes.

Nothing reaches `main` except through the merge queue. Do not merge `main`
into a queued branch; the queue updates it. A draft is never armed; add
`tag:no-auto-merge` to keep a ready pull request out of the queue.

## Required checks

One check is required: **`gate`**. **`safety-review`** also runs; it is
advisory while the project has a single maintainer and becomes required
again when a second maintainer can review.

`gate` passes only when every check it calls passes:

| Check                      | What fails it                                                                                               |
| :------------------------- | :---------------------------------------------------------------------------------------------------------- |
| `semantic-pull-request`    | Title not in Conventional Commits form                                                                      |
| `dco`                      | A commit without its author's `Signed-off-by:` line                                                         |
| `spell-check-differential` | An unknown word in a changed file; add real terms to `.cspell.json`                                         |
| `pre-commit`               | A formatting or lint hook (`pre-commit run --all-files` locally)                                            |
| `json-schema-check`        | A `config/*.param.yaml` that does not match its `schema/*.schema.json`                                      |
| `build-and-test`           | clippy (`-D warnings`), a test, rustdoc, cargo-deny, or an image that does not build                        |
| `contract-check`           | `play_launch check --locked --strict` on a contract, or a deployment parameter file against its node schema |

`safety-review` ([`.github/workflows/safety-review.yaml`](.github/workflows/safety-review.yaml))
fails a pull request that touches the safety core until a qualifying review
approves its head commit (Review, below). It is a separate check because it
must rerun when a review is submitted or dismissed, and a review does not
rerun `gate`. It passes at once for a pull request that touches no
safety-core path, and in the merge queue.

## Commits and titles

- **Sign off every commit** (Developer Certificate of Origin):
  `git commit -s`. The sign-off certifies that you may submit the change under
  the repository's license. The human author signs off; a tool never does.
  Commits by dependabot and the sync workflows' bot are exempt, as with
  Autoware's DCO app.
- **No AI trailers.** Commits carry no `Co-authored-by` or session trailer
  for an AI tool; disclose AI use in the pull request instead (below).
- **Pull request titles** use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/):
  `type(scope): description`, the description in lower case. Types: `feat`,
  `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`,
  `revert`. The scope is the package or crate, for example
  `feat(autoware_safety_island_msgs): add the HPC link types`.
- **Squash merges.** The queue squashes a pull request into one commit whose
  subject is the pull request title, so the title must be a good Conventional
  Commit subject; the authors' `Signed-off-by` lines stay in its body.
- Commit messages say why the change is made; the diff shows what.
- Keep a pull request to a size a reviewer can follow in one sitting.
- Force-push only before review starts; after that, add commits. The one
  exception is the operator's sign-off of agent-written commits (below),
  added when the operator first approves the diff and before the pull
  request is marked ready.

## Review

- Code owners ([`.github/CODEOWNERS`](.github/CODEOWNERS), generated from
  the `package.xml` maintainers) review the paths they own. An outside pull
  request needs one approval from a code owner; maintainers' own pull
  requests may merge on the gate alone while the project has few code owners.
- **The safety core needs an assigned reviewer.** A pull request that
  touches a path of [`.github/safety-core.toml`](.github/safety-core.toml)
  (the code of the partition-P0 nodes of
  [docs/PLAN-S32Z2.md](docs/PLAN-S32Z2.md) section 1.2, the bringup
  contracts, the system and platform files that realize the fault reaction,
  and the E2E configuration) needs an approving review of its head commit
  from a reviewer assigned on the pull request: a person other than the
  author, with write access. This holds for maintainers too. The
  `safety-review` check enforces it and lists the safety-core files the pull
  request touches; assign a reviewer on the pull request when it fails.
- A new push dismisses earlier approvals; unresolved review threads block the
  merge.
- Reviewers check the change against the design section or issue it cites.

## Where things go

| Change                                | Place                                                                                                                                                                  |
| :------------------------------------ | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| New island node (`N*`)                | Logic in `crates/si-nodes` (Rust, `no_std`, a `StepNode`); its package `src/autoware_si_<name>/`                                                                       |
| Ported Autoware node (`I*`)           | `src/<autoware package name>/`, C++ as in Autoware, on the nano-ros rclcpp-compatible API                                                                              |
| Message type                          | `.msg` in `src/autoware_safety_island_msgs/msg/`, every string and sequence bounded. Never a hand-written message struct                                               |
| Parameter                             | `schema/<node>.schema.json` + `config/<node>.param.yaml` in the node package; branch values in `src/autoware_safety_island_bringup/config/<branch>/`                   |
| Rate, budget, FTTI, priority, monitor | The node's contract `src/autoware_safety_island_bringup/launch/nodes/<node>.contract.yaml`; a hazard in the contract of the launch file that includes the nodes        |
| E2E profile, Data ID                  | `src/autoware_safety_island_bringup/config/e2e.yaml`; a row's age limit is `N1`'s `max_age` in its contract ([e2e-configuration.md](docs/design/e2e-configuration.md)) |
| Image, board, node set                | `src/autoware_safety_island_bringup/system.toml` and its launch file                                                                                                   |
| Platform code                         | `platforms/<platform>/` only. Shared crates never depend on it                                                                                                         |

Each fact has one source; do not restate a number in code or docs that a
contract, schema or message file already states.

## Issues and labels

An issue's kind is its issue type: `Feature` (a node or a port), `Task`
(work-package tasks and demos) or `Bug`. Its work package is its parent: each
milestone has a work-package tracking issue (`WP0` ... `WP10`), and the work
items, tasks and demos are its sub-issues. A tracking issue is an issue with
sub-issues. An issue that will not be worked on is closed as "not planned".

| Label                  | Meaning                                                                                          |
| :--------------------- | :----------------------------------------------------------------------------------------------- |
| `status:ready`         | Acceptance tests and design references are named; owners, members and collaborators may claim it |
| `status:blocked`       | Waiting on another issue or a decision                                                           |
| `status:held`          | Paused by a maintainer; not claimable                                                            |
| `status:needs-triage`  | Opened from outside and not triaged yet (set by a bot)                                           |
| `status:stale`         | No recent activity (set by the stale bot; nothing is closed automatically)                       |
| `component:*`          | Part of the system: `island`, `hpc`, `msgs`, `platform`, `bringup`, `contracts`                  |
| `partition:*`          | The plan's partition: `p0` ... `p4`, `p3s`                                                       |
| `tag:imported-node`    | An Autoware node ported to the island (`I*`)                                                     |
| `tag:good-first-issue` | An entry point for new contributors                                                              |
| `type:*`               | Pull requests only: `ci`, `documentation` (path labeler), `github-actions`, `cargo` (dependabot) |
| `tag:no-auto-merge`    | Keep this pull request out of auto-merge                                                         |
| `run:integration`      | Run the integration lane on this pull request (maintainers apply it)                             |

An open issue without `status:ready` still needs its design or its
acceptance tests.

[`.github/labels.yaml`](.github/labels.yaml) is the full list.

## Claiming an issue

- Comment `/claim` on an issue labelled `status:ready` that has no assignee,
  no `status:held` or `status:blocked` label and no open linked pull request;
  a bot assigns you. Only ready issues can be claimed, by people and by
  agents' operators alike, and only by the repository's owners, members and
  collaborators (outside participants ask for the Triage role first).
  `/claim` and `/release` help trusted users' AI agents; restricting them
  keeps outsiders from interfering.
- An operator running agents names the session: `/claim <session name>`. The
  bot's reply names it, and it goes to the Owner field of the work board
  when the project uses one
  ([work-management.md](docs/design/work-management.md) section 9).
- Issues live in GitHub Issues only. Find claimable ones with
  `gh issue list --label status:ready --search no:assignee` or the GitHub
  UI.
- Open a pull request that closes the issue within 14 days. A claim with no
  linked open pull request after 14 days is released, with a comment; claim
  it again if you are still on it.
- Comment `/release` (or `/unclaim`) to release an issue you will not
  finish.

## AI-assisted contributions

The [Autoware AI contribution policy](https://autowarefoundation.github.io/autoware-documentation/main/contributing/ai-contribution-policy/)
applies to everyone, maintainers included. In this repository that means:

- **The operator is the author.** You review every line an agent wrote
  before it leaves your machine, can explain it unaided, and sign off
  (`git commit -s`). No AI `Co-authored-by` or session trailers.
- **Sign off at your first approval.** When you have read the agent's diff
  and approve it, sign off its commits (or have the agent add your sign-off
  on your instruction) before you mark the pull request ready. That rebase
  is the only force-push after your own review; once anyone else reviews,
  add commits instead.
- **What an agent may post, and what it drafts.** An agent pushes branches,
  may open a pull request as a draft, and may post the routine commands
  `/claim <session name>` and `/release` from your account. Marking a pull
  request ready is yours: it is your attestation, and it arms auto-merge.
  Issues, other comments and reviews an agent drafts are reviewed by you
  before they are posted.
- **Disclose and verify.** Fill in the pull request's "AI usage" section:
  the tool, the extent, what you reviewed, and the tests you ran.
- **At most 5 ready pull requests per operator.** Keep further work as
  drafts or local branches until one merges. One issue per pull request; an
  issue too large for one reviewable pull request is split into sub-issues
  first. Bulk work runs as sub-issues of a tracking issue the maintainers
  agreed on.
- **Answer reviews yourself.** AI-generated analysis in a reply is quoted
  and marked as such, under your own conclusion.

Coding agents working in this repository follow [CLAUDE.md](CLAUDE.md)
([AGENTS.md](AGENTS.md) points to it).

## Files you do not format

The plan documents (`docs/ARCHITECTURE.md`, `docs/PLAN-S32Z2.md`, ...),
`README.md` and the slides are maintained by the plan owner; pre-commit skips
them.
