<!-- cspell:ignore ipfrag rmem -->

# Repository setup for administrators

The workflows are in the repository; the settings below are not, because they
need administrator rights. Apply them once.
[design/work-management.md](../design/work-management.md) explains why each
one exists.

## 1. Settings

- **Settings > General > Pull Requests**: allow squash merging only (turn
  merge commits and rebase merging off), with the pull request title as the
  default commit message; enable "Allow auto-merge" (`auto-arm` and the bot
  pull requests use it) and "Always suggest updating pull request branches".
- **Settings > General > Features**: enable Discussions. Keep the categories
  Q&A (`q-a`) and Ideas (`ideas`), and add Feature requests (slug
  `feature-requests`) and Design: the issue forms' `config.yml` links to the
  first three.
- **Settings > Actions > General**: allow GitHub Actions and the actions of
  `autowarefoundation/*`, `actions/*`, `pre-commit/*`,
  `streetsidesoftware/*`, `amannn/*`, `EmbarkStudios/*`, `tibdex/*` and
  `peter-evans/*`, or all actions. Require approval for first-time
  contributors' workflow runs.
- **Settings > Actions > General > Workflow permissions**: check "Allow
  GitHub Actions to create and approve pull requests". The default token
  permission may stay read-only; each workflow asks for what it needs.
- **Settings > Collaborators and teams**: give outside participants the
  Triage role (label, assign, close duplicates); Write and Maintain stay with
  the core team.

## 2. Protect `main` with the two rulesets

| Ruleset                                                          | Rules                                                                                                                                                                                                                                                    | Bypass                           |
| :--------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------- |
| A, [`main.json`](../../.github/rulesets/main.json)               | Pull request required, review threads resolved; merge queue: squash, all-green grouping, up to 5 entries, 5 min wait to fill a group, 60 min check timeout; required check `gate` (`safety-review` advisory); linear history; no force push; no deletion | none                             |
| B, [`main-review.json`](../../.github/rulesets/main-review.json) | One approving review from a code owner; stale approvals dismissed on push                                                                                                                                                                                | Maintain role, for pull requests |

Apply them with the GitHub CLI:

```bash
repo=autowarefoundation/L4SafetyIsland_Implementation
gh api -X POST "repos/$repo/rulesets" --input .github/rulesets/main-review.json
```

and, for `main`, create it (`-X POST` as above) or, if it exists already,
update it in place:

```bash
id=$(gh api "repos/$repo/rulesets" --jq '.[] | select(.name == "main") | .id')
gh api -X PUT "repos/$repo/rulesets/$id" --input .github/rulesets/main.json
```

Or in the web interface: **Settings > Rules > Rulesets > New ruleset > Import
a ruleset**, choose the file, check the rules listed above, and save with
enforcement **Active**.

**The Maintain role's id.** A bypass actor of type `RepositoryRole` names a
base role by number. GitHub's REST reference does not list the numbers; the
GitHub Terraform provider documents them as `maintain` = 2, `write` = 4,
`admin` = 5
([`docs/resources/repository_ruleset.md`](https://github.com/integrations/terraform-provider-github/blob/main/docs/resources/repository_ruleset.md),
section `bypass_actors`). `main-review.json` uses 2. After applying it,
check that the web interface lists "Maintain" in the ruleset's bypass list.

**Before relying on ruleset B**, test that auto-merge honours the bypass:
open a scratch pull request as a maintainer, let `auto-arm` arm it, and check
that the queue takes it without an approval. Auto-arm enables auto-merge
with the workflow token, so GitHub may judge the bypass for
`github-actions[bot]` rather than the author. If the pull request waits for
a review, disable ruleset B (enforcement **Disabled**); maintainers then
review outside pull requests and arm them by hand, and ruleset A still
requires no approval.

## 3. Labels

[`.github/labels.yaml`](../../.github/labels.yaml) lists the labels and the
old names each replaces. Check the plan, then apply it; renames keep the
labels on their issues:

```bash
python3 .github/scripts/sync_labels.py           # dry run
python3 .github/scripts/sync_labels.py --apply
```

It needs `gh` with a token that may edit labels, and PyYAML. Labels the file
does not know are left as they are. `--delete` deletes them too, except
GitHub's own (`duplicate`, `invalid`, under `keep`); a name the file defines
or replaces is never deleted. Check its dry run first:

```bash
python3 .github/scripts/sync_labels.py --delete           # dry run
python3 .github/scripts/sync_labels.py --delete --apply
```

Apply the labels before relying on the issue forms or `/claim`. An issue
form adds only labels that already exist, so the work-item form's
`type:task` and `status:needs-design` are dropped until then, and `/claim`
acts only on issues labelled `status:ready`.

The path labeler creates a label it applies when the label does not exist
yet, grey and without a description. When such a label also has an old name
in use, the dry run reports `CONFLICT`, and `--apply` applies everything
else. Merge each conflict by hand: move the issues and pull requests from the
old label to the new one, delete the old label, and run the script again.

```bash
repo=autowarefoundation/L4SafetyIsland_Implementation
old=island-node new=component:island
for n in $(gh issue list --repo "$repo" --state all --label "$old" --limit 1000 --json number --jq '.[].number') \
  $(gh pr list --repo "$repo" --state all --label "$old" --limit 1000 --json number --jq '.[].number'); do
  gh issue edit "$n" --repo "$repo" --add-label "$new" --remove-label "$old"
done
gh label delete "$old" --repo "$repo" --yes
```

## 4. Organization App secrets

`sync-files` and `update-codeowners-from-packages` open their pull requests
with a GitHub App token, as in every Autoware repository. They skip while the
organization secrets `APP_ID` and `PRIVATE_KEY` are not available to this
repository. Once the secrets are available but the App is not installed on
this repository, they fail at "Generate token" with HTTP 404 on every
scheduled run. Ask the organization's administrators to install the Autoware
bot App on this repository (contents and pull requests: write) and to make
the two secrets available to it. Their pull
requests carry `tag:bot` and arm auto-merge themselves; ruleset B makes them
wait for a code owner's approval.

The stale bot reads [`.github/stale.yml`](../../.github/stale.yml) where the
organization has the Stale app installed; include this repository there.

## 5. Register the integration runner

The `integration` workflow runs on a self-hosted runner and is skipped until
one exists. The runner is a container per job on a Linux x86_64 host with an
NVIDIA GPU; CARLA runs beside it in a long-lived container.
[`ci/runner/README.md`](../../ci/runner/README.md) has the details; the
steps below are the ones that need the host's root or the repository's
admin. Which machine hosts the runner, and how the board's runner (`l4si-hil`)
links to it, are still open; nothing below assumes either.

1. **The host, once, as root.**
   - Docker with the compose plugin, and the NVIDIA container toolkit with
     its runtime registered (`nvidia-ctk runtime configure --runtime=docker`,
     then restart Docker).
   - An account for the runner loop, in the `docker` group. That group is
     root-equivalent on the host: give the account to nobody else.
   - Socket buffers for the scenario side's DDS (point clouds), which a
     container cannot raise:

     ```bash
     tee /etc/sysctl.d/99-l4si-dds.conf <<'EOF'
     net.core.rmem_max=2147483647
     net.ipv4.ipfrag_time=3
     net.ipv4.ipfrag_high_thresh=134217728
     EOF
     sysctl --system
     ```

   - Room on Docker's data root for about 100 GB of images (CARLA 1.0, the
     Autoware 2.1.0 base and devel images, the runner images) plus the build
     cache.

2. **The images and CARLA**, as the runner account, from a checkout of
   `main`: `ci/runner/build.sh`,
   `docker compose -f ci/runner/compose.yaml build carla` (CARLA 1.0 with its
   AdditionalMaps pack, about 7 GB to download), then
   `docker compose -f ci/runner/compose.yaml up -d --wait carla`.
3. **A token for registration.** An admin makes a fine-grained personal
   access token with "Administration: Read and write" on this repository (or
   "Self-hosted runners: Read and write" on the organization, for an
   organization runner) and stores it on the host only, mode 600, in
   `~/.config/l4si-runner/token` of the runner account. It never goes into
   the repository, a container, a workflow or a secret.
4. **The runner loop**, as the runner account, under a service manager (a
   systemd user unit with lingering enabled, or tmux):

   ```bash
   export L4SI_RUNNER_REPO=autowarefoundation/L4SafetyIsland_Implementation
   ci/runner/register.sh loop
   ```

   It keeps CARLA up and registers one just-in-time, ephemeral runner per
   job with the labels `self-hosted,linux,x64,l4si-integration`;
   `ci/runner/register.sh list` shows it, as does **Settings > Actions >
   Runners**.

5. **Settings > Secrets and variables > Actions > Variables**: add
   `L4SI_INTEGRATION_RUNNER` = `true`. The nightly schedule then runs the
   smoke suite; rollout step R1 ends when it has been green for a week.
6. Leave `L4SI_INTEGRATION_IN_MERGE_QUEUE` unset until the island runs in
   the loop (rollout step R3). Then set it to `true`, and add `integration`
   to ruleset A's required checks once it has been green for a week there.

A pull request runs it when a maintainer adds `run:integration` and its
branch is in this repository; fork pull requests run it in the merge queue.

The fault cases (`.github/workflows/scenario.yaml`) run on the same runner
under the same variable: dispatch it with the island's tier, or add
`run:scenario` to a pull request. `L4SI_SCENARIO_IN_MERGE_QUEUE` = `true`
also runs them on the merge queue; leave it unset until the island's nodes
for the first case are in the image.

## 6. Code owners and DCO

- [`.github/CODEOWNERS`](../../.github/CODEOWNERS) is generated from the
  `package.xml` maintainers and
  [`.github/CODEOWNERS-manual`](../../.github/CODEOWNERS-manual); edit the
  latter for paths without a package. A maintainer named by email must have
  that address verified on their GitHub account.
- The DCO is checked by the `dco` job of the gate. Installing the
  [DCO GitHub App](https://github.com/apps/dco), as other Autoware
  repositories do, is optional; it duplicates that job.
