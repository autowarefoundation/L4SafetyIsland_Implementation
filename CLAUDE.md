# Rules for coding agents

These rules apply to any coding agent working in this repository. They
restate [CONTRIBUTING.md](CONTRIBUTING.md) and the operator section of
[docs/maintainers.md](docs/maintainers.md) for agents; where they differ,
those two win and this file is out of date.

## Flow

- Work on an issue labelled `status:ready` that your operator claimed
  (`/claim <session name>`). Its acceptance tests are your stopping
  condition; an issue without them is not ready. One issue per pull request.
- Issues live in GitHub Issues only; find work with `gh issue list` (for
  example `--label status:ready --search no:assignee`) or the GitHub UI.
- Only owners, members and collaborators may `/claim` and `/release`: the
  commands serve trusted users' agents and keep outsiders from interfering.
- Every change goes through a pull request and the merge queue, which
  squash-merges it. Never push to `main`, never merge `main` into a branch
  that is in the queue, never force-push a branch once its review has
  started; add commits instead.
- Required check `gate`. `safety-review` reports which
  `.github/safety-core.toml` paths a change touches; it is advisory while the
  project has one maintainer. Run the fast lane before pushing:
  `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`,
  the Cortex-R52 clippy line of [docs/testing.md](docs/testing.md),
  `pre-commit run --all-files`, and `nros build --all` when `src/` changed.
- Never sign off as yourself and add no `Co-authored-by` or session trailer
  for an AI tool. Add the operator's sign-off (`git commit -s` with the
  operator's git identity) only when the operator instructs it, at their
  first approval of the diff and before the pull request is marked ready;
  that rebase is the only force-push allowed after the operator's review.
- Pull request titles: Conventional Commits, lower-case description; the
  title becomes the commit subject on `main`. Fill in the template, including
  "Acceptance" (each acceptance item of the issue to the test that proves it)
  and "AI usage" with a verification statement (tool, agent session, extent,
  self-review, tests run) for the operator to edit. A `feat` or `fix` pull
  request closes its issue (`Closes #<number>`); the gate checks it.
- You may push branches, open pull requests as drafts, and post
  `/claim <session name>` and `/release` for your operator. Never mark a pull request
  ready or arm auto-merge yourself: ready is the operator's attestation.
  Draft issues, other comments and reviews for the operator to review before
  they are posted.
- An operator has at most 5 ready pull requests at a time; keep further work
  as drafts or local branches. Bulk work runs only as sub-issues of a
  tracking issue the maintainers agreed on.

## Sources of truth

One source per fact (table in
[docs/design/implementation-conventions.md](docs/design/implementation-conventions.md)
section 5). Edit the source, regenerate, never patch the generated side:

- message types: `src/autoware_safety_island_msgs/msg/*.msg`, bounded;
  no hand-written message structs in Rust or C++;
- parameters: the node package's `schema/` and `config/`; branch values in
  the bringup's `config/<branch>/`;
- deployments: `src/autoware_safety_island_bringup/system.toml` and its launch
  file; a branch is a launch argument, never a `cfg` or `#ifdef`;
- rates, budgets, FTTIs, priorities, monitors: the bringup's contract;
- E2E Data ID per interface: the bringup's `launch/interfaces.contract.yaml`
  (CAN FD rows and the profiles: `config/e2e.yaml`); age limits on each
  subscriber's contract row;
- toolchains: `rust-toolchain.toml`, `nros-toolchain.toml`.

Never commit `build/`, `generated/`, `.cargo/` or `src/*/metadata/`; nano-ros
writes them.

## Language and layout

- Ported Autoware packages (`I*`) stay C++, on nano-ros's rclcpp-compatible
  API, under their Autoware name in `src/`.
- New island nodes (`N*`) are Rust: logic as a `si_nodes::StepNode` in
  `crates/si-nodes` (`no_std`, no heap after init, no I/O, no middleware
  type), bound to endpoints by a package in `src/`.
- `crates/` never depends on `platforms/` or `src/`. Platform code lives only
  in `platforms/`.
- `#![forbid(unsafe_code)]` holds in the workspace; a crate that needs
  `unsafe` (a driver) says why in its README and keeps it in `platforms/`.

## Content

- English, keyboard ASCII in commits, pull requests and docs.
- Cite the design by section of `design/RFC_L4_SafetyIslandDesign` (tag
  `v1.0`) and the plan by file and section.
- Keep generated text minimal: no comments that narrate the code, no
  narration of your process in commits or pull requests.
- Do not edit the plan documents or the slides unless the change is asked
  for.
