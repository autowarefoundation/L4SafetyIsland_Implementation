# Issue and work management

|            |                                                                                                                                                                            |
| :--------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Status     | **Decided** (2026-11-26, by the user); amended 2026-12-10 (section 9) and 2026-12-11 (section 4.1); the open points are listed in section 8                                |
| Supersedes | C7 of [implementation-conventions.md](implementation-conventions.md) (the README progress counts)                                                                          |
| Inputs     | Autoware's contribution guidelines, its AI contribution policy, `autowarefoundation/sync-file-templates`, the `.github/` of `autoware_universe`, nano-ros's agent workflow |

This note records how the repository manages its work: where work is
written down, how people and coding agents pick it up, and how a change
reaches `main`. It adopts Autoware's workflow and adds what open
participation and large-scale AI contribution need.

## 1. Summary

- **GitHub is the one source for work.** Issues replace the issue files
  (`.github/milestones/*.json`); tracking issues with native sub-issues
  replace the phase documents and the README progress counts.
- **Autoware's workflow, adopted as is.** Namespaced labels, the synced issue
  and pull request templates, Conventional Commit titles, DCO, the path
  labeler, the stale bot, CODEOWNERS from `package.xml`, `sync-files` from
  `sync-file-templates`, and squash merges.
- **Open participation.** An issue gets `status:ready` once its acceptance
  tests are named; owners, members and collaborators claim a ready issue
  with `/claim`; claims expire; outside participants get Triage.
- **Large-scale AI contribution inside Autoware's AI contribution policy.**
  Agents work on ready issues with acceptance tests; the human operator
  reviews every item before it is posted, signs off and discloses; a cap per
  operator keeps the queue reviewable.
- **Auto-arm for maintainers.** A pull request a maintainer marks ready is
  armed for auto-merge at once; the merge queue runs the full gate (and
  integration) on the merged result and squash-merges it.

## 2. Where the repository stood

Before this change:

| Area             | State                                                                                                                                                                                                                                   |
| :--------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Issues           | 63 GitHub issues in milestones M0-M7, generated from `issues.json` + `issue_patches.json` by `create_milestones.py`; each carries an `issue-key` comment. Edits on GitHub drift from the JSON                                           |
| Phase tracking   | `docs/MILESTONES.md`, `docs/PLAN-S32Z2.md`, one tracking issue (#1, `I*` import), README progress counts kept by `update-progress.yml` (bot branch, dispatched gate, guard)                                                             |
| Labels           | Not namespaced: `wp0`-`wp10`, `P0`-`P4`, `island-node`, `hpc-node`, `demo`, `s32z2`, `tracking`, `work-item`, `imported-node`, GitHub defaults                                                                                          |
| Already Autoware | Lint configuration and pre-commit, spell-check-differential, json-schema-check, semantic pull request title (in `gate`), DCO (in `gate`), PR template with "AI usage", CODEOWNERS, dependabot, C6 (no AI trailers; the human signs off) |
| Merge            | Ruleset: merge queue with `REBASE`, one required check `gate`, 0 approvals. The repository settings allow squash only. The two disagreed                                                                                                |

## 3. GitHub as the single source of work

### 3.1 Issues

- Every `issue-key` in `issues.json` exists as an issue (checked
  2026-11-26: 48 of 48, and every edit of `issue_patches.json` applied), so
  `issues.json`, `issue_patches.json`, `milestones.json`,
  `create_milestones.py`, `sync-milestones.yml`, `edit-issues.yml` and
  `replace_in_issues.py` are deleted. Bulk edits after that are plain
  `gh issue edit` runs.
- Milestones stay as GitHub milestones, managed by hand (eight of them; dates
  only). The narrative moves to tracking issues.
- Issue forms (`.github/ISSUE_TEMPLATE/`): Autoware's synced `bug.yaml` and
  `task.yaml`, plus an L4 `work-item.yaml`: behaviour, nodes, work package,
  acceptance tests (checklist), RFC references. Each sets its issue type
  (section 4.1). `config.yml` turns blank
  issues off and sends questions, feature requests and ideas to this
  repository's Discussions, as Autoware does.
- Design decisions stay in `docs/design/` (conventions, C1-C7, ASI reuse).
  Issues track work; documents record decisions. A design question opens as a
  Discussion and ends as a document change.

### 3.2 Tracking issues instead of phase documents

Modelled on rust-lang's tracking issues:

- **One tracking issue per work package** (`WP0: ...` to `WP10: ...`), in
  its milestone, and per cross-cutting area (CI and runner, S32Z2 board
  bring-up, X5H platform after C5). The structure is milestone, then
  work-package tracking issue, then its work items, tasks and demos as
  sub-issues (section 4.1).
- **Body:** goal, exit criteria, design links, open questions. Kept current by
  the owner.
- **Children:** GitHub sub-issues, not markdown checklists. Closing a child
  updates the parent's progress bar.
- **Status:** comments on the tracking issue ("this week: N3 merged, N7
  blocked on #18"). The history a phase document kept becomes the thread.
- **No label:** an issue with sub-issues is a tracking issue; only
  maintainers edit the body.
- **Views:** optionally, the work board of section 9.3, over the issues.

`docs/MILESTONES.md` shrinks to an index of tracking-issue links. The README
progress counts are dropped: sub-issue progress shows the same numbers live.
That removes `update-progress.yml`, `update_progress_counts.py`, the bot
branch, the `workflow_dispatch` entry of `gate.yaml` and its guard, and with
them the last gap the guard left open (a branch could edit its own
`gate.yaml`). C7 is superseded.

## 4. Autoware's workflow, folded in

| Autoware convention                                              | Here                                                                                                                                                                                                                                                                                                                                                                |
| :--------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `sync-files` from `autowarefoundation/sync-file-templates`       | Adopted with `.github/sync-files.yaml` listing the files that apply unchanged (below). Its pull requests carry `tag:bot`, `tag:sync-files` and go through the queue. Needs the organization's `APP_ID` / `PRIVATE_KEY` secrets; it skips without them                                                                                                               |
| Synced issue templates (`bug`, `task`, `config`)                 | Adopted, plus the L4 `work-item` form. `config.yml` is synced with its Discussions links rewritten to this repository; `bug.yaml` and `task.yaml` with a `type:` line added (issue types `Bug`, `Task`), each by a `pre-commands` rewrite in `sync-files.yaml`                                                                                                      |
| Synced PR template                                               | Kept as is: L4's already matches and adds "Acceptance", "Effects on system behavior" and "AI usage"                                                                                                                                                                                                                                                                 |
| `semantic-pull-request` (Conventional Commit title)              | Kept, reported through `gate`. With squash merges the title becomes the commit subject on `main`                                                                                                                                                                                                                                                                    |
| Scope = component (advisory)                                     | `feat(si_hpc_supervisor): ...`, `fix(si-hal): ...`, `ci: ...`                                                                                                                                                                                                                                                                                                       |
| DCO                                                              | Kept in `gate`. Squash keeps the authors' `Signed-off-by` lines in the commit body                                                                                                                                                                                                                                                                                  |
| Squash merge; avoid force-push during review                     | The merge queue squashes (the settings already allow squash only). Force-push only before review starts; after that, add commits                                                                                                                                                                                                                                    |
| `pr-labeler` (`actions/labeler`, path to label)                  | Adopted: `src/autoware_si_*` to `component:island`, `src/autoware_safety_island_msgs` to `component:msgs`, the bringup to `component:bringup`, its contract to `component:contracts`, `crates/`, `platforms/` to `component:platform`, `ci/`, `.github/` to `type:ci`, `docs/` to `type:documentation`                                                              |
| `update-codeowners-from-packages`                                | Adopted: CODEOWNERS generated from `package.xml` maintainers; Rust crates, platforms, CI in `.github/CODEOWNERS-manual`                                                                                                                                                                                                                                             |
| `stale.yml` (`status:stale`, never auto-close)                   | Adopted for pull requests and issues; the claim expiry (section 5) is separate                                                                                                                                                                                                                                                                                      |
| `run:` labels gate costly CI (`run:build-and-test-differential`) | `run:integration` starts the CARLA job on the self-hosted runner for a pull request, through Autoware's `require-label` workflow. Triage can apply labels, so the pull request trigger runs only for branches of this repository; fork pull requests get integration in the merge queue, after review. The queue runs integration on every merge group once enabled |
| Review by code owners; anyone with write access merges           | Section 7: outside pull requests need one code-owner approval; maintainers are armed on ready                                                                                                                                                                                                                                                                       |
| Discussions for questions, ideas, large changes                  | Discussions enabled on the repository (Q&A, Ideas, Design); `config.yml` links there                                                                                                                                                                                                                                                                                |
| `github-release`, `bump-version`                                 | Later, with the first tagged release                                                                                                                                                                                                                                                                                                                                |
| AI contribution policy                                           | Binding; section 6 shows how the AI lane fits it                                                                                                                                                                                                                                                                                                                    |

The synced set is the files L4 uses unchanged or with a `pre-commands`
rewrite: the issue templates,
`stale.yml`, `sync-files.yaml`, `update-codeowners-from-packages.yaml`,
`.markdownlint.yaml`, `.prettierrc.yaml`, `.prettierignore`, `.yamllint.yaml`
and `CODE_OF_CONDUCT.md`. Not synced, because L4 changed them on purpose:
`.pre-commit-config.yaml` (Rust formatter, excluded plan files), the
`pre-commit`, `semantic-pull-request` and `spell-check-differential`
workflows (called from `gate` with `workflow_call`, not on `pull_request`),
`CONTRIBUTING.md` (the L4 section) and the pull request template.

### 4.1 Issue types, sub-issues and labels

Amended 2026-12-11: issues are classified by GitHub's issue types and
sub-issues, not by labels, and the label set shrinks to what types and
sub-issues cannot say.

- **Issue types** (the organization's): `Feature` for a node or a port
  (the `work-item` form), `Task` for a work-package task or a demo (the
  `task` form; a demo's title is `Demo Dn: ...`), `Bug` (the `bug` form).
- **Structure:** milestone, then the work package's tracking issue
  (`WP0: ...` to `WP10: ...`), then its work items, tasks and demos as
  sub-issues. A tracking issue is an issue that has sub-issues; it needs no
  label. The work package of an issue is its parent, so there are no `wp:`
  labels.
- **Not planned:** an issue that will not be worked on is closed as "not
  planned", not labelled.
- **Design still open:** an open issue without `status:ready`; there is no
  `needs-design` label.

[`.github/labels.yaml`](../../.github/labels.yaml) is the list and
[`.github/scripts/sync_labels.py`](../../.github/scripts/sync_labels.py)
applies it (dry run by default; `--delete` removes the labels the file no
longer lists). Renames keep the labels on their issues
(`gh label edit --name`).

| Namespace    | Labels                                                                                                                                       | Replaces                            |
| :----------- | :------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------- |
| `type:`      | Pull requests only: `documentation`, `ci` (path labeler); `github-actions`, `cargo` (dependabot)                                             | `documentation`                     |
| `component:` | `island`, `hpc`, `msgs`, `platform`, `bringup`, `contracts`                                                                                  | `island-node`, `hpc-node`           |
| `status:`    | `ready`, `blocked`, `held`, `needs-triage`; `stale` (the synced `stale.yml` sets it)                                                         | new                                 |
| `partition:` | `p0` ... `p4`, `p3s` (the plan's partitions)                                                                                                 | `P0` ... `P4`, `P3s`                |
| `tag:`       | `imported-node`, `good-first-issue`, `no-auto-merge`; `bot`, `sync-files`, `update-codeowners-from-packages` (the synced workflows set them) | `imported-node`, `good first issue` |
| `run:`       | `integration`                                                                                                                                | new                                 |

`P0`-`P4` and `P3s` name the plan's partitions ("Partition P0: safety
core"), not priorities, so they move to `partition:` rather than Autoware's
`priority:`; the work board derives its Severity from them (section 9.3).
`duplicate` and `invalid` stay as GitHub defines them. Removed on
2026-12-11: `wp:*` (the parent issue), `type:bug`, `type:new-feature`,
`type:improvement`, `type:task`, `type:demo` (issue types), `type:testing`,
`type:build`, `status:needs-design`, `status:info-needed`,
`status:help-wanted`, `status:wont-fix`, `platform:*`, `simulator:carla`,
`tag:tracking` (an issue with sub-issues).

## 5. Open participation

```text
Discussion      -> issue           -> design decided, -> status:ready -> /claim     -> pull request
(idea, design)     (not ready)        tests written                     (assigned)     Closes #N
```

- **Ready means checkable.** A maintainer sets `status:ready` only when the
  issue names its acceptance tests and design references. Ready issues are
  the only ones open to claiming, by people and by agents alike.
- **Claims.** A `/claim [session name]` comment on a ready, unassigned issue
  makes a bot assign the commenter (`claim.yaml`, on `issue_comment`;
  section 9.3); `/release` or `/unclaim` releases it. Only the repository's
  owners, members and collaborators may claim: `/claim` and `/release` help
  trusted users' AI agents, and restricting them keeps outsiders from
  interfering. A daily job (`claim-expiry.yaml`) drops a claim that has no
  linked open pull request 14 days after it was made, and comments why. It
  touches only assignments the claim bot made; maintainers' own assignments
  stay. `tag:good-first-issue` marks entry points.
- **Dependencies.** An issue that waits on another issue records it as a
  GitHub issue dependency ("blocked by"), not with a label: `/claim` refuses
  an issue blocked by an open issue, naming each blocker, and the board shows
  it as Held (section 9.3). It becomes claimable when its last blocker
  closes. `status:blocked` stays for waits that are not an issue: a decision,
  an outside party.
- **Roles.** Outside participants get Triage (label, assign, close
  duplicates). Write and Maintain stay with the core team; code ownership
  follows `package.xml`.
- **Docs.** `CONTRIBUTING.md` (Autoware's guidelines, with an L4 section),
  for public contributors: the label meanings, the claim flow, the AI lane,
  the pull request cap. [`maintainers.md`](../maintainers.md), for
  maintainers and operators: triage, readiness, agent sessions, the board,
  labels, rulesets and the workflow table. `getting-started.md` and
  `testing.md` exist.

## 6. Large-scale AI contribution

Autoware's AI contribution policy binds every Autoware Foundation repository,
maintainers included. It welcomes agents and protects reviewer attention.
The L4 lane keeps agents productive inside it:

| Policy rule                                     | How the L4 lane meets it                                                                                                                                                                                                                                                                                                   |
| :---------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Understand everything; review your own PR first | Agents work locally ("working autonomously in private is fine"). The operator reads the diff and runs a clean-context review agent before the pull request leaves draft                                                                                                                                                    |
| Do not let agents post unattended               | Agents push branches, may open pull requests as drafts and post the routine commands `/claim` and `/release`. The operator marks a pull request ready: that is the human attestation, and it is also what arms auto-merge. Issues, other comments and reviews an agent drafts are reviewed per item before they are posted |
| Disclose; verification statement                | The PR template's "AI usage" section: tool, agent session, extent, self-review, tests run. The agent drafts it; the operator edits and owns it                                                                                                                                                                             |
| Authors are humans; never sign as the agent     | C6: no AI trailers. The operator signs off (`git commit -s`) and is the author; an agent adds the operator's sign-off only on the operator's instruction, at the operator's first approval and before ready. That rebase is the one force-push allowed after the operator's own review                                     |
| Small PRs                                       | One issue per pull request; an issue too large for one reviewable pull request is split into sub-issues first                                                                                                                                                                                                              |
| Do not mass-produce; agree on bulk campaigns    | Cap: at most 5 non-draft pull requests per operator at a time. Bulk work runs as sub-issues of a tracking issue the maintainers agreed on, which is the campaign agreement                                                                                                                                                 |
| Maintainable, concise output                    | Review rejects noise. `CLAUDE.md` / `AGENTS.md` tell agents the repository's rules (layout, sources of truth, commit style, minimal text)                                                                                                                                                                                  |

What carries over from nano-ros's agent workflow: one claim per issue (no
duplicate work), acceptance tests as the agent's stopping condition, a local
run of the same checks before marking ready, required checks that cover
everything the local gate covers (a pull request lane that skipped builds
once broke nano-ros main), and the merge queue re-testing the merged result.
What does not carry over: agents marking pull requests ready or arming
them on their own, which the policy forbids.

## 7. Pull request flow and auto-arm

```text
branch           -> operator review, -> PR ready      -> auto-arm     -> approval        -> queue: gate     -> squash to main,
(agent or human)    local checks        (title, DCO)     (maintainer)    (outside PRs)      + integration      issue closes
```

### 7.1 Auto-arm workflow

- [`.github/workflows/auto-arm.yaml`](../../.github/workflows/auto-arm.yaml)
  runs on `pull_request` (`opened`, `ready_for_review`, `reopened`). The
  Autoware Foundation organization does not start `pull_request_target`
  workflows, so a fork's pull request gets a read-only token: auto-arm and
  `pr-labeler` skip it, and a maintainer arms and labels it by hand.
- It arms a pull request that is not a draft, has no `tag:no-auto-merge`, and
  whose author has the `maintain` or `admin` role (collaborator permission
  API, `role_name`). Action: `gh pr merge --auto --squash`.
- It enforces the per-operator cap of section 6: when the author has more
  than 5 open non-draft pull requests in this repository, this one included,
  it does not arm and comments why, once per pull request
  ([`auto_arm.py`](../../.github/scripts/auto_arm.py)).
- It checks out the default branch for its script, never the pull request's
  code; permissions `contents: write`, `pull-requests: write`.
- Auto-merge armed with the workflow token merges as `github-actions[bot]`,
  and GitHub starts no workflow for that push, so `gate` does not run again
  on `main` after such a merge; the pull request's own `gate` run (or the
  merge queue's `merge_group` run, once the queue is on) is the check.
- Draft is the opt-out: open as draft, mark ready when it is reviewed.
  Converting back to draft does not disarm by itself; add `tag:no-auto-merge`
  or run `gh pr merge --disable-auto`.

### 7.2 Rulesets

| Ruleset                                                                          | Rules                                                                                                                                                                                                         | Bypass                           |
| :------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | :------------------------------- |
| `main` (A, [`main.json`](../../.github/rulesets/main.json))                      | Pull request required; merge queue (`SQUASH`, all-green grouping, up to 5); required check `gate` (`safety-review` advisory, section 7.3); linear history; no force push or deletion; review threads resolved | nobody                           |
| `main-review` (B, [`main-review.json`](../../.github/rulesets/main-review.json)) | One approving review from a code owner; stale approvals dismissed on push                                                                                                                                     | Maintain role, for pull requests |

Result: outside pull requests wait for a code owner's approval and merge on
it; maintainer pull requests merge when `gate` and the queue pass.

**To verify before relying on B:** that auto-merge honours a ruleset bypass
when the review rule is unmet. Auto-arm enables auto-merge with the workflow
token, so the actor GitHub checks may be `github-actions[bot]` rather than the
maintainer. Test on a scratch pull request. If the bypass does not apply,
keep ruleset B off, keep 0 required approvals, and let `auto-arm` skip
non-maintainers: a maintainer reviews an outside pull request and arms it by
hand.

**Autoware's default is review for every pull request.** Maintainer
self-merge without review is the bootstrap mode for a two-maintainer project.
Once each component has two code owners, turn the bypass off; auto-arm still
saves the round trip, because an armed pull request merges the moment it is
approved.

### 7.3 Safety-core review

Decided by the operator on 2026-12-11: a change to the safety core needs an
approving review from a reviewer assigned on the pull request, a person
other than the author with write access, not from a fixed code owner. For
the safety core this replaces the code-owner review of ruleset B, and the
Maintain bypass does not apply to it.

- **Scope**, one file:
  [`.github/safety-core.toml`](../../.github/safety-core.toml). The code of
  the partition-P0 nodes of [PLAN-S32Z2.md](../PLAN-S32Z2.md) section 1.2
  (`N1`-`N4`, `N8`, `I1`-`I3`, `I5`-`I7`, `I16`: their `crates/si-nodes`
  modules, their packages in `src/`, their bringup launch, expect and branch
  parameter files), `crates/si-core`, the bringup contracts and `rlm.lock`,
  `system.toml` and the top-level launch files, `platforms/s32z2`, the E2E
  configuration and its checker, and the rule's own files. A unit test keeps
  the node list equal to the P0 rows of the plan.
- **Why a check and not a ruleset rule.** A ruleset cannot scope a required
  review to paths, and a global approval count would hold every pull
  request. The workflow
  [`safety-review.yaml`](../../.github/workflows/safety-review.yaml) runs
  [`check_safety_review.py`](../../.github/scripts/check_safety_review.py)
  and reports `safety-review`. It was a required status check of ruleset A
  until 2026-12-13; while the project has a single maintainer it is
  advisory, because the author cannot approve their own pull request. It runs
  on `pull_request` (opened, synchronize, reopened, ready for review),
  `pull_request_review` (submitted, dismissed, edited) and `merge_group`.
  It is separate from `gate` because a review does not rerun `gate`.
- **Rule.** No safety-core path touched (new or old path of each changed
  file): pass. Otherwise pass only if, among reviewers other than the author
  whose collaborator role is write, maintain or admin, the latest review of
  at least one is an approval of the current head commit. A comment does not
  replace an approval; a later "changes requested" or a dismissal does; an
  approval of an earlier commit does not count, as with
  `dismiss_stale_reviews_on_push`. A failure lists the safety-core files and
  says "assign a reviewer on the pull request".
- **Merge queue.** The check passes on `merge_group` without looking: a pull
  request is queued only with its required checks passed, a push takes it out
  of the queue, and a required check that does not report for a merge group
  stalls the queue.
- **Security.** Permissions `contents: read`, `pull-requests: read`. The job
  never checks out or runs pull request code: it checks out the base branch
  for the script and the list, and reads the files and reviews through the
  API. A read-only token is enough, so pull requests and reviews from forks
  work. Residual gap: on `pull_request` and `pull_request_review` GitHub runs
  the workflow file of the pull request's merge commit, so a pull request
  that edits `safety-review.yaml` runs its own copy. That file is in the
  safety core, so the change shows as one; reviewers and the merge-queue
  operator must not merge a change to it without review. Closing the gap needs a
  `workflow_run` relay that evaluates from the default branch and posts the
  check through the Checks API.

## 8. Changes and decisions

| #   | Change                                                                                                                                                                                                                                       | Who                      |
| :-- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :----------------------- |
| 1   | This note; conventions sections 4-6, C7 superseded; `CONTRIBUTING.md` L4 section; `CLAUDE.md` / `AGENTS.md`                                                                                                                                  | pull request             |
| 2   | `.github/`: issue forms, `labeler.yaml` + `pr-labeler.yaml`, `stale.yml`, `sync-files.yaml` + workflow, `update-codeowners-from-packages.yaml`, `auto-arm.yaml`, `claim.yaml` + `claim-expiry.yaml`; `integration.yaml` on `run:integration` | pull request             |
| 3   | Remove the issue JSON, its scripts and workflows, `update-progress.yml`, the progress script, the dispatched-gate guard, the README counts; `MILESTONES.md` becomes an index                                                                 | pull request             |
| 4   | Labels: rename and create per section 4.1 (`sync_labels.py --apply`)                                                                                                                                                                         | maintainer               |
| 5   | Tracking issues M0-M7 and areas; attach existing issues as sub-issues; `status:ready` on issues with acceptance tests                                                                                                                        | maintainer, scripted     |
| 6   | Settings: auto-merge on, squash only, Discussions on, Actions may create pull requests; rulesets A and B; organization App secrets for sync-files and CODEOWNERS ([repository-setup.md](../ci/repository-setup.md))                          | maintainer               |
| 7   | Section 9: `dev-workflow.toml`, the copied tools in `.github/scripts/`, `needs-triage.yaml`, `board-status.yaml`, `claim.yaml` with Owner                                                                                                    | pull request             |
| 8   | Labels `status:held` and `status:needs-triage` (`sync_labels.py --apply`)                                                                                                                                                                    | maintainer               |
| 9   | Only if the project wants status on a board: the board's organization, App, board and repository variables (section 9.4)                                                                                                                     | operator                 |
| 10  | Section 4.1 amendment: issue types on the forms, `Kind` and `Severity` on the board; after merge `sync_labels.py --apply`, then `sync_labels.py --delete --apply`                                                                            | pull request, maintainer |
| 11  | Section 7.3: `safety-core.toml`, `safety-review.yaml`, `check_safety_review.py`; after merge, add `safety-review` to ruleset A's required checks (`main.json`)                                                                               | pull request, maintainer |

| Question                                                                                                              | State                                                                                                                   |
| :-------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------- |
| Issues on GitHub, tracking issues replace phase documents                                                             | **Decided**                                                                                                             |
| Drop the README progress counts                                                                                       | **Decided**                                                                                                             |
| Outside pull requests need one code-owner approval; maintainers auto-armed                                            | **Decided**, pending the bypass test (section 7.2)                                                                      |
| `/claim` bot with 14-day expiry                                                                                       | **Decided**                                                                                                             |
| Adopt Autoware's workflow: labels, sync-files, labeler, stale, CODEOWNERS, squash, Discussions, `run:integration`     | **Decided**                                                                                                             |
| Per-operator cap of 5 ready pull requests                                                                             | **Decided**                                                                                                             |
| Agents push branches and the operator opens the pull request, versus agents open drafts the operator marks ready      | **Decided** (2026-12-11): agents may open drafts and post `/claim` and `/release`; the operator marks ready (section 6) |
| GitHub Project board                                                                                                  | Optional (2026-12-11): only when the project wants status on a board (section 9.4)                                      |
| `/claim <session name>` to Owner, optional Status automation, triage loop from nano-ros RFC-0149 D3                   | **Decided** (2026-12-10), section 9                                                                                     |
| An issues mirror (RFC-0149 D3)                                                                                        | **Not adopted** (2026-12-11): issues live in GitHub Issues only                                                         |
| Claims only from owners, members and collaborators                                                                    | **Decided** (2026-12-10), sections 5 and 9.3                                                                            |
| Sign-off timing for agent-written commits                                                                             | **Decided** (2026-12-11): at the operator's first approval, before ready (section 6)                                    |
| Swap the copied tools for nano-ros's shared ones                                                                      | Open: when nano-ros#6210 lands (section 9.5)                                                                            |
| Classify issues by issue type and sub-issues; fewer labels                                                            | **Decided** (2026-12-11), section 4.1                                                                                   |
| Safety-core changes need an assigned reviewer's approval (not a code owner), enforced by the `safety-review` check    | **Decided** (2026-12-11), section 7.3                                                                                   |
| `safety-review` advisory while the project has a single maintainer (the author cannot approve their own pull request) | **Decided** (2026-12-13); required again when a second maintainer can review                                            |

## 9. Claim owner, triage loop and optional work board

Amendment of 2026-12-10, decided by the operator. It adopts the issue
workflow of nano-ros
[RFC-0149](https://github.com/NEWSLabNTU/nano-ros/blob/116679610978eebe923f72ff092f39dd51ecc988/docs/design/0149-dev-ci-workflow.md)
D3 and its 2026-12-05 amendment ("work items as sub-issues, and one board"),
whose tools are in phase-596 W3, W11 to W11l and W12. The tools are copied
into [`.github/scripts/`](../../.github/scripts/), each with a header naming
its nano-ros path and commit, until
[nano-ros#6210](https://github.com/NEWSLabNTU/nano-ros/issues/6210) makes
them shareable (section 9.5).

### 9.1 What is adopted, what stays Autoware's

| From RFC-0149 D3                                                  | Here                                                                                                                                                                                           |
| :---------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Each open work item is a sub-issue of its tracking issue          | Already section 3.2; an item that splits gets sub-issues of its own. Titles keep this repository's form, not `phase-NNN Wn`                                                                    |
| One Projects (v2) board with Status, Phase, Release, Owner        | Optional. If used: Status, Owner, Kind, Severity and GitHub's own Milestone, Parent issue and Sub-issues progress. Milestone replaces Phase; Release waits for the first tagged release        |
| `/claim <session name>` writes Owner; the assignee is the account | Adopted: every agent session of an operator acts through the operator's account, so the session name goes to Owner when a board is used. `/release` clears it; `/unclaim` stays as its synonym |
| Status follows the checkpoints contributors already pass          | Adopted as an option (section 9.3): only when the project wants status on a board                                                                                                              |
| Agents read a local mirror of the issues, never poll the API      | Not adopted: issues live in GitHub Issues only, with no mirror and no issue documents; agents find work with `gh issue list` or the GitHub UI                                                  |
| A `needs-triage` loop for outside contributors (phase-596 W12)    | Adopted with `status:needs-triage` (section 9.2)                                                                                                                                               |
| `A-`, `C-`, `S-`, `P-`, `R-` labels                               | Not adopted: the tools read roles, mapped onto Autoware's namespaces (section 9.2)                                                                                                             |
| nano-ros's merge-queue arming, first-pass review agent (D9)       | Not adopted: `auto-arm` and the squash queue stay (section 7); no review bot for now                                                                                                           |

What stays as Autoware has it: the label namespaces (section 4.1), the one
required check `gate` with no path filter, `sync-files`, DCO, Conventional
Commit titles, the squash merge queue and `auto-arm`. The new workflows are
not required checks; the tools' tests run in `pre-commit`, inside `gate`.

### 9.2 Roles and labels

The copied tools read label names by role from
[`.github/dev-workflow.toml`](../../.github/dev-workflow.toml), in the format
nano-ros#6210 proposes, so no tool names a label of its own:

| Role         | nano-ros                  | Here                            | Read by                                              |
| :----------- | :------------------------ | :------------------------------ | :--------------------------------------------------- |
| `hold`       | `S-held`, `S-parked`, ... | `status:held`, `status:blocked` | `/claim` refuses; the board shows Held               |
| `release`    | `R-nrosN`                 | none yet                        | the board's Release                                  |
| `area`       | `A-` prefix               | `component:` prefix             | triage                                               |
| `class`      | `C-` prefix               | `type:` prefix                  | (none yet; pull request labels only)                 |
| `triage`     | `needs-triage`            | `status:needs-triage`           | `needs-triage.yaml` adds it                          |
| `triaged_by` | area or class             | area only                       | an issue with a `component:` label counts as triaged |
| `ready`      | (none)                    | `status:ready`                  | `/claim` needs it (section 5)                        |
| `severity`   | (none)                    | `partition:` label to Severity  | the board's Severity (section 9.3)                   |

- **One hold list.** nano-ros holds claims on `S-held`, `S-parked`,
  `S-deferred` and `S-needs-ruling` but shows `S-held`, `S-parked` and
  `S-blocked` as Held; here one list serves both, so a held item is never
  claimable and never In progress.
- **Open blockers.** A role nano-ros does not have, `open_blocker_holds =
true`, makes an open issue that blocks an item (GitHub's issue
  dependencies, "blocked by") hold it the same way as a hold label: `/claim`
  refuses it and the board shows it as Held.
- **Triage.** An issue opened by someone who is not an owner, member or
  collaborator, with no `component:` label, gets `status:needs-triage`.
  Issues carry no `type:` label; the form sets the issue type. A maintainer
  triages it: the first reply, the `component:` label, the issue type and
  the parent, then removes `status:needs-triage`. The
  queue is `gh issue list --label status:needs-triage`.
- **Finding work.** Issues live in GitHub Issues only. Agents and people
  find work with `gh issue list` (for example
  `gh issue list --label status:ready --search no:assignee`) or the GitHub
  UI.
- **New labels**, in [`labels.yaml`](../../.github/labels.yaml):
  `status:held` (paused by a maintainer; not claimable) and
  `status:needs-triage`.

### 9.3 Claims, Owner and Status

- `/claim [session name]` assigns the commenter when the commenter is an
  owner, member or collaborator of the repository (outside participants get
  Triage, section 5, and are collaborators), the issue is open and labelled
  `status:ready`, it has no assignee, no hold label, no open linked pull
  request and no open issue blocking it (issue dependencies, section 5). A
  linked pull request is one that closes the issue (a closing
  keyword, or the Development sidebar); a mention does not count. Otherwise
  the bot replies with every reason, each open blocker by number
  ([`issue_claim.py`](../../.github/scripts/issue_claim.py)). The 14-day
  expiry of section 5 is unchanged. `/claim` and `/release` help trusted
  users' AI agents; restricting them to owners, members and collaborators
  keeps outsiders from interfering.
- The session name, for example `/claim l4 agent 3`, is reported in the
  bot's reply and, when a board is configured, written to its Owner;
  `/release` and the expiry clear it.
- The board is optional: it is used only when the project wants status on
  a board. If it is, [`board-status.yaml`](../../.github/workflows/board-status.yaml)
  keeps Status a function of the issue's state, on issue events and every
  10 minutes:

| State, highest first                | Status      |
| :---------------------------------- | :---------- |
| closed                              | Done        |
| a hold label, or an open blocker    | Held        |
| an open pull request that closes it | In review   |
| an assignee                         | In progress |
| otherwise                           | Todo        |

- When the board has the fields Kind and Severity, the same run keeps them
  too; a board without them is left alone. Kind, first match: an issue with
  sub-issues is Tracking; issue type `Bug` is Bug; a title starting with the word `Demo`
  is Demo; issue type `Task` is Task; issue type `Feature` is Work item;
  otherwise Discussion. Severity comes from the `severity` role of
  `dev-workflow.toml`: `partition:p0` Critical, `p1` High, `p2` Medium,
  `p3`, `p3s`, `p4` Low; an issue with no partition label keeps the
  Severity it has. `board_status.py --sweep --dry-run` prints the changes
  without writing.

- The board writes use a token minted from a GitHub App holding only the
  board organization's Projects read and write; a workflow's `GITHUB_TOKEN`
  cannot write an organization board. Issue writes (assign, label, comment)
  stay on `GITHUB_TOKEN`.
- Every board step is skipped until the variables and secret of section
  9.4 are set.

### 9.4 Setting up the board (optional, operator)

Only when the project wants status on a board. The board lives in an
organization the operator controls, not in `autowarefoundation`. Until
these steps are done, the board steps do nothing.

1. **Organization.** Create or pick the organization that will own the
   board. A board owned by a personal account does not work with an App's
   organization permission.
2. **App.** In that organization, Settings > Developer settings > GitHub
   Apps > New GitHub App: no webhook; organization permission **Projects:
   read and write**; no repository permission. Generate a private key and
   note the App ID. Install the App on that organization only.
3. **Board.** In that organization, Projects > New project (table), for
   example "L4 work". Fields: Status (single select: Todo, In progress, In
   review, Held, Done), Owner (text), optionally Kind (Tracking, Work item,
   Demo, Task, Bug, Discussion) and Severity (Critical, High, Medium, Low);
   show Milestone, Parent issue and
   Sub-issues progress. Views: In review (`status:"In review"`, grouped by
   Parent issue); Remaining in a milestone (`milestone:"M1 ..."
-status:Done`); Held (`status:Held`); By owner (`is:open`, sorted by
   Owner); Untriaged (`label:status:needs-triage is:open`). Built-in
   workflows: item closed sets Done.
4. **Items.** Add this repository's tracking issues and work items to the
   board (Add item, then search the repository). Whether the built-in
   auto-add workflow offers a repository of another owner is to be checked;
   nothing here adds items (section 9.5).
5. **Repository settings.** Settings > Secrets and variables > Actions:
   variables `L4SI_BOARD_OWNER` (the organization's login),
   `L4SI_BOARD_NUMBER` (the board's number, from its URL) and
   `L4SI_BOARD_APP_ID`; secret `L4SI_BOARD_APP_KEY` (the private key). Once
   the three variables are set, a missing or wrong key fails the board steps
   rather than skipping them.
6. **Check.** Run `board-status` by hand (Actions > board-status > Run
   workflow) and read "swept N item(s)" in its log; then `/claim <name>` on
   a test issue on the board and see Status and Owner change.

### 9.5 Rollout, and what waits for nano-ros#6210

The pieces land in one pull request and switch on in this order:

1. **Triage and claim.** Create `status:held` and `status:needs-triage`
   (`sync_labels.py --apply`, [repository-setup.md](../ci/repository-setup.md)
   section 3) before merging, or the triage job fails on the first outside
   issue. The claim rules apply on merge.
2. **Board, if wanted.** Section 9.4, when the organization and the App
   exist.

Left to nano-ros#6210, and not done here:

- **Adding items.** The board automation never adds an item; a board of
  another owner may need `addProjectV2ItemById` in the sweep.
- **Reading this repository with the board App's token.** The App is
  installed on the board's organization only; that its token reads this
  public repository's issues in the same query as the board is to be
  checked when the board exists.
- **A shared, pinned copy.** When #6210 moves the tools to a repository of
  their own, the copies here and this file's loader are replaced by it, and
  [`dev-workflow.toml`](../../.github/dev-workflow.toml) follows its final
  format.
