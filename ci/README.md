# ci

The self-hosted integration lane: the runner container and the utilities that
run Autoware (HPC side), the safety island and
[scensim](https://github.com/NEWSLabNTU/scensim) on CARLA together.

| Path                          |                                                                                                                                                                  |
| ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`runner/`](runner/README.md) | the CI images, the compose file (CARLA + runner), runner registration                                                                                            |
| `scripts/`                    | stack up, simulator readiness, run a suite, collect artifacts, tear down (`scripts/integration.sh` does all five); `scripts/emulator.sh` boots an emulated image |
| `testbench/`                  | the scensim testbench: pilots, scenarios and suites                                                                                                              |
| `testbench-island/`           | the fault-case testbench: the island between Autoware and the car ([the HPC-loss case](testbench-island/case/README.md))                                         |

The workflow is [`.github/workflows/integration.yaml`](../.github/workflows/integration.yaml).
It runs `ci/scripts/integration.sh` and `ci/scripts/emulator.sh` and is skipped on a repository without a
registered `l4si-integration` runner. The fault cases run through
[`.github/workflows/scenario.yaml`](../.github/workflows/scenario.yaml) and
`ci/scripts/scenario.sh`. See
[docs/testing/integration.md](../docs/testing/integration.md),
[docs/testing.md](../docs/testing.md) and
[docs/ci/repository-setup.md](../docs/ci/repository-setup.md).
