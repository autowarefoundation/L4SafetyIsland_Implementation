# L4 Safety Island for Autoware - Implementation and Demo

This repository implements and demonstrates the software of the
[L4 Safety Island for Autoware](https://github.com/autowarefoundation/RFC_L4_SafetyIslandDesign)
design: the island nodes that run beside Autoware's main computer (the HPC)
and keep the vehicle safe when the HPC fails. It is built on
[nano-ros](https://github.com/NEWSLabNTU/nano-ros).

| Item            | Value                                                                                                                                                                                                                                       |
| :-------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Design document | _L4 Safety Island for Autoware - Software Design_, Part 1, Release V1.0 (version 20261023)                                                                                                                                                  |
| Source          | [`autowarefoundation/RFC_L4_SafetyIslandDesign`](https://github.com/autowarefoundation/RFC_L4_SafetyIslandDesign), tag [`v1.0`](https://github.com/autowarefoundation/RFC_L4_SafetyIslandDesign/releases/tag/v1.0), the `design/` submodule |

Node identifiers (`I*` migrated Autoware nodes, `N*` new island nodes, `H*`
new HPC nodes, behaviours `B1`-`B6`) follow the design document.

## Status

Early development: the foundations and the safety floor (milestones M0 and
M1) on the S32Z2 island, FreeRTOS + nano-ros.

Progress lives on GitHub: the
[milestones](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/milestones)
and one tracking issue per work package, whose sub-issues show what is done
([docs/MILESTONES.md](docs/MILESTONES.md)):

| Milestone   | Work packages                                                                                                                                                                                                         |
| :---------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| M0          | [WP0](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/87) Foundations, [WP1](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/88) Phase 0 on the S32Z280-400EVB  |
| M1, demo D1 | [WP2](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/89) Base layer, [WP3](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/90) The safety floor                |
| M2          | [WP4](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/91) Fallback control tier, [WP5](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/92) Island sensing chain |
| M3, demo D3 | [WP6](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/93) B3, pull over                                                                                                                    |
| M4, demo D4 | [WP7](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/94) B1, ODD degradation and the guardian role                                                                                        |
| M5, demo D5 | [WP8](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/95) B6 joystick and B5 tele-operation                                                                                                |
| M6, demo D2 | [WP9](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/96) B2, lane hold after HPC loss                                                                                                     |
| M7          | [WP10](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/97) Audit and options                                                                                                               |

## Platforms

Two safety-island platforms, one shared code base (design section 9.5, D10):

| Design branch  | Platform                                                                                                   |
| :------------- | :--------------------------------------------------------------------------------------------------------- |
| Least-Cost     | NXP S32Z2: S32Z280 on the S32Z280-400EVB, FreeRTOS + nano-ros ([platform choice](docs/PLATFORM-CHOICE.md)) |
| Maximum-Safety | Renesas R-Car X5H                                                                                          |

## Quick start

On Ubuntu 22.04 with ROS 2 Humble, Rust (rustup) and nano-ros installed as
[docs/getting-started.md](docs/getting-started.md) shows. No board is needed.

```bash
git clone --recurse-submodules https://github.com/autowarefoundation/L4SafetyIsland_Implementation.git
cd L4SafetyIsland_Implementation
cargo test --workspace                       # shared Rust crates
source /opt/ros/humble/setup.bash
nros build --all                             # images: host, host_maximum_safety, host_freertos, s32z2
nros run autoware_safety_island_bringup:host
```

## Repository layout

| Path         | Content                                                                                                                                                                                       |
| :----------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/`    | Shared `no_std` Rust: `si-core`, `si-hal`, `si-nodes` (node logic as pure step functions), `si-sensors`                                                                                       |
| `platforms/` | Per-platform Rust: `host`, `s32z2`                                                                                                                                                            |
| `src/`       | nano-ros packages: messages (`autoware_safety_island_msgs`), node packages (new nodes in Rust, ported Autoware nodes in C++), the bringup with images, launch, contract and branch parameters |
| `design/`    | The design baseline, submodule at tag `v1.0`                                                                                                                                                  |
| `ci/`        | Self-hosted integration lane                                                                                                                                                                  |
| `docs/`      | Getting started, testing, architecture and the plan                                                                                                                                           |
| `slides/`    | Slide decks presenting the plan and the test infrastructure                                                                                                                                   |

## Documentation

| Document                                                                                                    | Content                                                                                                                                |
| :---------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------- |
| [docs/getting-started.md](docs/getting-started.md)                                                          | Set up a Linux machine, build and test, run the host image                                                                             |
| [docs/testing.md](docs/testing.md)                                                                          | Test levels, the local fast lane, the CI lanes                                                                                         |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)                                                                | How the two platforms share code: layers, rules, node placement, open points                                                           |
| [docs/design/implementation-conventions.md](docs/design/implementation-conventions.md)                      | How Autoware's conventions apply to the Rust and nano-ros code base                                                                    |
| [docs/PLAN-S32Z2.md](docs/PLAN-S32Z2.md)                                                                    | Implementation and demo plan on NXP S32Z2: node inventory, dependency order, work packages, tests, demos                               |
| [docs/WP0-WP3-SafetyFloor.md](docs/WP0-WP3-SafetyFloor.md)                                                  | WP0-WP3 node by node: messages, the WP1 partition map and board setup, inputs/outputs, tests, demo D1                                  |
| [docs/MILESTONES.md](docs/MILESTONES.md)                                                                    | Index of the milestones M0-M7 and their tracking issues                                                                                |
| [docs/PLATFORM-CHOICE.md](docs/PLATFORM-CHOICE.md)                                                          | Why the S32Z280-400EVB is the Least-Cost board; the S32K389EVB-Q437 assessed and not chosen                                            |
| [Design RFC, tag `v1.0`](https://github.com/autowarefoundation/RFC_L4_SafetyIslandDesign/releases/tag/v1.0) | The design this repository implements                                                                                                  |
| [slides/L4SafetyIsland-ImplementationPlan.pdf](slides/L4SafetyIsland-ImplementationPlan.pdf)                | Slide deck presenting the plan: phases, work packages, partitions, issues ([source](slides/L4SafetyIsland-ImplementationPlan.tex))     |
| [slides/2026-12_l4_test_infrastructure.pdf](slides/2026-12_l4_test_infrastructure.pdf)                      | Slide deck on the test infrastructure: Autoware and the safety island tested together in the loop (Reference Design WG, December 2026) |

## Getting help

- Questions: [Discussions, Q&A](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/discussions/categories/q-a).
- Bugs: the [bug form](https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/new?template=bug.yaml).

## Contributing

Contributing: [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Apache License 2.0 ([LICENSE](LICENSE)). Copyright 2026 The Autoware Foundation ([NOTICE](NOTICE)).
