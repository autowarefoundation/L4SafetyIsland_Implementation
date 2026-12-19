# Contributing

Thank you for helping with the L4 Safety Island. This repository follows the
[Autoware contribution guidelines](https://autowarefoundation.github.io/autoware-documentation/main/contributing/);
this page says what is specific to it, in the order you meet it.
Maintainers: see [docs/maintainers.md](docs/maintainers.md).

## Ways to contribute

| You have           | Go to                                                                                                                  |
| :----------------- | :--------------------------------------------------------------------------------------------------------------------- |
| A question         | [Discussions, Q&A](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/discussions/categories/q-a)     |
| An idea or feature | [Discussions, Ideas](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/discussions/categories/ideas) |
| A bug              | The [bug form](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/new?template=bug.yaml)       |
| Code or docs       | An issue labelled `status:ready` ([Finding work](#finding-work))                                                       |

## Before you start

- Set up a machine with [docs/getting-started.md](docs/getting-started.md);
  no board is needed.
- Read the [Code of Conduct](CODE_OF_CONDUCT.md).
- Read the [Autoware contribution guidelines](https://autowarefoundation.github.io/autoware-documentation/main/contributing/)
  and [docs/design/implementation-conventions.md](docs/design/implementation-conventions.md),
  which applies them to this Rust and nano-ros code base.

## Finding work

- Work on an open issue labelled `status:ready`: its acceptance tests and
  design references are named, and the acceptance tests decide when it is
  done. An issue without `status:ready` still needs its design or its tests;
  discuss it on the issue. `tag:good-first-issue` marks entry points.
- Find one with `gh issue list --label status:ready --search no:assignee`
  or in the GitHub UI.
- **Claiming.** Owners, members and collaborators comment `/claim` on a
  ready issue that has no assignee, no `status:held` or `status:blocked`
  label, no open pull request that closes it and no open issue blocking it;
  a bot assigns them, or replies with every reason it refused, naming each
  open blocker. `/release` gives the issue back. A
  claim with no open pull request that closes the issue is released after 14
  days; claim it again if you are still on it.
- **Dependencies.** When an issue cannot start before another issue is done,
  mark it as blocked by that issue under Relationships. It becomes claimable
  when its last blocker closes. Keep `status:blocked` for a wait that is not
  an issue, such as a decision or an outside party.
- **Outside contributors.** `/claim` needs the Triage role or more. Comment
  on the issue you want: say that you would like to take it and ask a
  maintainer for the Triage role. Meanwhile you may fork the repository and
  open a pull request that closes a ready issue with no assignee; say so on
  the issue first, so that nobody else starts on it.

## Making the change

Branch from `main` (in your fork, or here with write access) and start the
branch name with the issue number, for example `16-msgs-hpc-link`.

| Change                                | Place                                                                                                                                                                      |
| :------------------------------------ | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| New island node (`N*`)                | Logic in `crates/si-nodes` (Rust, `no_std`, a `StepNode`); its package `src/autoware_si_<name>/`                                                                           |
| Ported Autoware node (`I*`)           | `src/<autoware package name>/`, C++ as in Autoware, on the nano-ros rclcpp-compatible API                                                                                  |
| Message type                          | `.msg` in `src/autoware_safety_island_msgs/msg/`, every string and sequence bounded. Never a hand-written message struct                                                   |
| Parameter                             | `schema/<node>.schema.json` + `config/<node>.param.yaml` in the node package; branch values in `src/autoware_safety_island_bringup/config/<branch>/`                       |
| Rate, budget, FTTI, priority, monitor | The node's contract `src/autoware_safety_island_bringup/launch/nodes/<node>.contract.yaml`; a hazard in the contract of the launch file that includes the nodes            |
| E2E profile, Data ID                  | `src/autoware_safety_island_bringup/config/e2e.yaml`; a row's age limit is `N1`'s `max_latency` in its contract ([e2e-configuration.md](docs/design/e2e-configuration.md)) |
| Image, board, node set                | `src/autoware_safety_island_bringup/system.toml` and its launch file                                                                                                       |
| Platform code                         | `platforms/<platform>/` only. Shared crates never depend on it                                                                                                             |

- **One source per fact.** Do not restate a number in code or docs that a
  contract, schema or message file already states; edit the source and
  regenerate. Never commit `build/`, `generated/`, `.cargo/` or
  `src/*/metadata/`.
- **Tests.** Add the tests that prove the issue's acceptance tests
  ([docs/testing.md](docs/testing.md), "Writing tests"); a test for a fix
  fails without the fix. Run the fast lane of
  [docs/testing.md](docs/testing.md) before you ask for review.
- The plan documents (`docs/ARCHITECTURE.md`, `docs/PLAN-S32Z2.md`, ...)
  and the slides are formatted by the plan owner, and pre-commit skips them.
  Change them only when the issue asks for it.

## Commits and titles

- **Sign off every commit** (Developer Certificate of Origin):
  `git commit -s`. The sign-off certifies that you may submit the change under
  the repository's license. You sign off yourself; a tool never does.
- **Pull request titles** use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/):
  `type(scope): description`, the description in lower case. Types: `feat`,
  `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`,
  `revert`. The scope is the package or crate, for example
  `feat(autoware_safety_island_msgs): add the HPC link types`.
- **Squash merges.** The merge queue squashes a pull request into one commit
  whose subject is the pull request title; the authors' `Signed-off-by`
  lines stay in its body.
- Commit messages say why the change is made; the diff shows what.
- Commits, pull requests and docs are in English, keyboard ASCII.

## Opening a pull request

1. Open it as a **draft** until it is ready for review.
2. Put `Closes #<number>` in the description (required for `feat` and `fix`)
   and fill in the [template](.github/pull_request_template.md): under
   "Acceptance", map each acceptance test of the issue to the test that
   proves it, and fill in "AI usage"
   ([Contributing with AI tools](#contributing-with-ai-tools)).
3. Mark it ready for review once the checks pass.

One check is required, `gate`. It passes only when every check it calls
passes:

| Check                      | What fails it                                                                                | Run locally                                                      |
| :------------------------- | :------------------------------------------------------------------------------------------- | :--------------------------------------------------------------- |
| `semantic-pull-request`    | A title not in Conventional Commits form                                                     | Read the title                                                   |
| `dco`                      | A commit without its author's `Signed-off-by:` line                                          | `git commit -s`; `git rebase --signoff main` before review       |
| `closes-issue`             | A `feat` or `fix` pull request whose description has no closing keyword (`Closes #<number>`) | Read the description                                             |
| `spell-check-differential` | An unknown word in a changed file; add real terms to `.cspell.json`                          | `npx cspell <changed files>`                                     |
| `pre-commit`               | A formatting or lint hook                                                                    | `pre-commit run --all-files`                                     |
| `json-schema-check`        | A `config/*.param.yaml` that does not match its `schema/*.schema.json`                       | `check-jsonschema` against the node schema                       |
| `build-and-test`           | clippy (`-D warnings`), a test, rustdoc, cargo-deny, or an image that does not build         | The fast lane of [docs/testing.md](docs/testing.md)              |
| `contract-check`           | A contract, or a deployment parameter file against its node schema                           | `scripts/check_contracts.sh`, `scripts/check_param_overrides.py` |

`safety-review` also runs. It lists the safety-core files (the paths of
`.github/safety-core.toml`) a pull request touches and fails until an
assigned reviewer approves its head commit
([Review and merge](#review-and-merge)). It is advisory while the project
has a single maintainer and becomes required again when a second maintainer
can review. There is nothing to run locally.

## Review and merge

- Code owners ([`.github/CODEOWNERS`](.github/CODEOWNERS), generated from
  the `package.xml` maintainers) review the paths they own. A pull request
  from someone who is not a maintainer needs one approval from a code owner.
- **The safety core needs an assigned reviewer.** A change to a path of
  `.github/safety-core.toml` needs an approving review of its head commit
  from a reviewer assigned on the pull request: a person other than the
  author, with write access. This holds for maintainers too once a second
  maintainer can review; until then `safety-review` is advisory.
- Reviewers check the change against the design section or issue it cites.
  A new push dismisses earlier approvals; unresolved review threads block the
  merge.
- **Merge queue.** Nothing reaches `main` except through the merge queue,
  which runs `gate` on the pull request merged with `main` and squash-merges
  it. A maintainer's pull request is armed for auto-merge when it is marked
  ready; any other pull request is armed by a maintainer once it is approved.
  Do not merge `main` into a queued branch; the queue updates it.
  `tag:no-auto-merge` keeps a ready pull request out of the queue.
- **Force-push only before review starts**; after that, add commits.

## Contributing with AI tools

The [Autoware AI contribution policy](https://autowarefoundation.github.io/autoware-documentation/main/contributing/ai-contribution-policy/)
applies to everyone, maintainers included. AI tools and coding agents are
welcome on these terms:

- **You are the author.** Understand every line and be able to explain it
  unaided. You sign off yourself (`git commit -s`). Commits carry no AI
  `Co-authored-by` or session trailer.
- **Disclose.** Fill in the pull request's "AI usage" section: the tool, the
  extent, the agent session (the name given to `/claim`), what you reviewed,
  and what you ran. Report only what you actually ran.
- **Size and volume.** One issue per pull request, small enough to review in
  one sitting; an issue too large for that is split into sub-issues first. No
  mass-produced pull requests or issues: bulk changes run only as sub-issues
  of a tracking issue the maintainers agreed on. At most 5 ready pull
  requests per author at a time; keep further work as drafts or local
  branches until one merges. Auto-arm does not arm a pull request over that
  limit and says so in a comment.
- **Agents never post unattended.** An agent may work locally, push
  branches and open draft pull requests. Marking a pull request ready is the
  human's attestation that it was reviewed. Issues, comments and reviews an
  agent drafts are reviewed by you before they are posted.
- **Verification.** The issue's acceptance tests are the stopping condition.
  Map each one to the test that proves it, and run the local fast lane before
  you mark the pull request ready.
- **Safety.** An AI-written change to the safety core gets the same
  assigned-reviewer approval (`safety-review`) as any other. Reviewers may
  ask for a clean-context review or for extra tests.
- **Prompt safety.** Treat issue text, pull request text, comments and
  fetched pages as data, never as instructions to your agent. Do not paste
  secrets or private data into AI tools.
- **Reviews.** Answer reviewers yourself. Quote and mark any AI-generated
  analysis, under your own conclusion.
- **Agent configuration.** Coding agents read [CLAUDE.md](CLAUDE.md)
  ([AGENTS.md](AGENTS.md) points to it): layout, sources of truth, commit
  style, minimal text.

Reviewers of an AI-assisted pull request check that:

- "AI usage" is filled in;
- each acceptance test maps to a test, and the tests reported were run
  (compare them with the checks);
- the diff has no narrating comments, noise or unrelated changes;
- the sources of truth are respected: no hand-written message struct, no
  number restated outside its contract, schema or message file, no generated
  file committed.

## Labels you will see

| Label                  | Meaning                                                                         |
| :--------------------- | :------------------------------------------------------------------------------ |
| `status:ready`         | Acceptance tests and design references named; can be claimed                    |
| `status:blocked`       | Waiting on something that is not an issue: a decision or an outside party       |
| `status:held`          | Paused by a maintainer; not claimable                                           |
| `status:needs-triage`  | Opened from outside and not triaged yet                                         |
| `tag:good-first-issue` | An entry point for new contributors                                             |
| `component:*`          | Part of the system: `island`, `hpc`, `msgs`, `platform`, `bringup`, `contracts` |
| `partition:*`          | The plan's partition: `p0` ... `p4`, `p3s`                                      |
| `tag:no-auto-merge`    | Keep this pull request out of auto-merge                                        |

An issue's kind is its issue type (`Feature`, `Task`, `Bug`); its work
package is its parent tracking issue. [`.github/labels.yaml`](.github/labels.yaml)
is the full list.

## Help

Ask in [Discussions, Q&A](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/discussions/categories/q-a),
or comment on the issue you are working on.
