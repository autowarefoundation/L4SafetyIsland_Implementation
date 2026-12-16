# Testing

The test levels follow [PLAN-S32Z2.md](PLAN-S32Z2.md) section 4. This page
says where each level lives and which CI lane runs it.

## Levels

| Level                    | What                                                                                               | Where                                                                                                 | Lane                                           |
| :----------------------- | :------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------- | :--------------------------------------------- |
| Unit (T1)                | Node logic as pure step functions; HAL types                                                       | `#[cfg(test)]` in `crates/*`, `platforms/host/tests/`                                                 | `build-and-test` (hosted)                      |
| Static                   | Message bounds, parameter files against schemas, contract rates and budgets                        | `src/*/msg`, `src/*/schema`, `src/*_bringup/launch/**/*.contract.yaml`                                | `json-schema-check`, `contract-check` (hosted) |
| Image build              | Every image of the bringup builds and links, host and S32Z2                                        | `src/autoware_safety_island_bringup/system.toml`                                                      | `build-and-test` (hosted)                      |
| Host integration (T2/T3) | Node step functions against scripted publishers and the HPC stub; golden traces (WP0 harness, #19) | `si_platform_host::harness`, `platforms/host/tests/`, golden traces in `platforms/host/tests/golden/` | `build-and-test` (hosted)                      |
| System integration       | Autoware on the HPC side + the island + the scenario world bridge                                  | `ci/`                                                                                                 | `integration` (self-hosted)                    |
| HIL (T4)                 | S32Z280-400EVB + HPC PC + CAN FD vehicle simulator (#23)                                           | `ci/`                                                                                                 | `integration` (self-hosted, board attached)    |

## Running the fast lane locally

The image build needs ROS 2 installed and sourced and the submodules checked
out (`git submodule update --init`, [getting-started.md](getting-started.md)).

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --exclude si-platform-host --target armv8r-none-eabihf -- -D warnings
pre-commit run --all-files
scripts/check_contracts.sh            # after building the message overlay, see getting-started.md
python3 scripts/check_param_overrides.py
python3 scripts/check_e2e.py
nros build --all
```

## Writing tests

- Test node logic through `si_nodes::StepNode::step` with explicit inputs and
  times. The node has no I/O, so a unit test needs no middleware, no clock and
  no RTOS.
- Script a node's inputs with the WP0 harness (`si_platform_host::harness`,
  [platforms/host/README.md](../platforms/host/README.md)): publishers with
  the faults of the design's section 8.4 threat table, the HPC stub, the
  bringup's E2E configuration and receive-side check, a runner in simulated
  time, and a golden trace. `SI_BLESS_GOLDEN=1 cargo test` rewrites a golden file;
  review its diff like code.
- `build-and-test` builds every `[image.<id>]` of the bringup's
  `system.toml` and runs each host image with `nros run --expect`. The texts a
  run must see live in `expect.toml` beside `system.toml`, one table per image;
  a `linux` image without one is refused
  (`.github/scripts/image_matrix.py`).
- A test for a fix must fail without the fix.
- A ported C++ package keeps Autoware's tests (`test/`) and runs them on the
  host image.
- A ported C++ node is tested in a host image of its own: a launch file in
  the bringup's `launch/test/`, an `[image.host_test_*]` row in
  `system.toml`, its table in `expect.toml` and a script component in
  `src/autoware_safety_island_test_harness` that prints `PASS` or `FAIL`
  ([its README](../src/autoware_safety_island_test_harness/README.md)).
  `build-and-test` runs each with `nros run --expect`. A host test may include
  the island node that feeds the ported one (`host_test_hpc_loss`: `N2` and
  `I7`); it counts cycles, not milliseconds.
- Timing claims come from contracts (stated) or from the target trace (#23,
  measured). A host run measures no timing.

## CI lanes

| Lane                           | Runner                                | Triggers                                  | Required     |
| :----------------------------- | :------------------------------------ | :---------------------------------------- | :----------- |
| `gate` and the checks it calls | GitHub-hosted                         | pull request, merge queue, push to `main` | yes (`gate`) |
| `integration`                  | self-hosted, label `l4si-integration` | manual, nightly, merge queue when enabled | not yet      |

`integration` is skipped on any repository where the variable
`L4SI_INTEGRATION_RUNNER` is not `true`, so forks never wait for a runner they
do not have. [ci/repository-setup.md](ci/repository-setup.md) says how to
register the runner and when to make the lane required.
