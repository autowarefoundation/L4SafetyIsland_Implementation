# autoware_safety_island_test_harness

## Purpose

Host tests of the island's ported C++ nodes (`I*`). The WP0 harness
(`si_platform_host::harness`) drives a Rust node's step function in
simulated time; a ported node is Autoware's C++ on nano-ros and has no step
function, so its test runs the node in a host image instead. A component of
this package scripts the node's inputs, stubs the nodes not built yet (the
feedback edges of docs/PLAN-S32Z2.md section 2.1), checks the reactions and
prints one `PASS` or `FAIL` line, which `nros run --expect` grades.

A host run measures no timing (docs/testing.md); a reaction bound here only
turns a missing reaction into a `FAIL` instead of a hang. The step times the
script prints are for reading.

## Components

| Component          | Image                   | Launch file                                       | What it checks                                                                                                                                                                                                        |
| :----------------- | :---------------------- | :------------------------------------------------ | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `MrmHandlerScript` | `host_test_mrm_handler` | `launch/test/mrm_handler_service_path.launch.xml` | `I7` mrm_handler calls OperateMrm on `I6`'s service (stubbed here) when the availability drops `autonomous`, when it goes silent and when `N3`'s mode is `EMERGENCY_STOP`, and cancels when the availability recovers |

## Running

```bash
source /opt/ros/humble/setup.bash
nros run autoware_safety_island_bringup:host_test_mrm_handler --expect "mrm_handler_script: PASS"
```
