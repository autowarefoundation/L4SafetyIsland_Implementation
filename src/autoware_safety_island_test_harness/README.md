# autoware_safety_island_test_harness

## Purpose

Host tests of the island's ported C++ nodes (`I*`), alone and with the island
node that feeds them. The WP0 harness
(`si_platform_host::harness`) drives a Rust node's step function in
simulated time; a ported node is Autoware's C++ on nano-ros and has no step
function, so its test runs the node in a host image instead. A component of
this package scripts the node's inputs, stubs the nodes not built yet (the
feedback edges of docs/PLAN-S32Z2.md section 2.1), checks the reactions and
prints one `PASS` or `FAIL` line, which `nros run --expect` grades. An island node
(`N*`) whose step function the harness already tests runs here, alone or
with the ported node it feeds, to test its nano-ros binding
(`TimeQualityScript`, `RouteStateScript`).

A host run measures no timing (docs/testing.md); a reaction bound here only
turns a missing reaction into a `FAIL` instead of a hang. The step times the
script prints are for reading. `HpcLossScript` counts `N2`'s availability
messages instead of time: a stall of the host stops the script, `N2` and
`I7` together, and adds no count. A quiet stretch a stall interrupts starts
again.

## Components

| Component                   | Image                             | Launch file                                       | What it checks                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| :-------------------------- | :-------------------------------- | :------------------------------------------------ | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CommandModeDeciderScript`  | `host_test_command_mode_decider`  | `launch/test/command_mode_decider.launch.xml`     | `I2` command_mode_decider decides every row of its decision table (`N3`'s 11 island modes by `N8`'s 4 severities), first with Autoware's initial stop request and then after the HPC requests the autonomous mode; within each island mode a worse verdict never selects a higher-ranked source (design V1.0 section 10.4); with both island inputs silent it decides no mode, the gate's built-in stop, and resumes when they return. `I3`'s status is stubbed                                                                                                                                                                     |
| `CommandModeSwitcherScript` | `host_test_command_mode_switcher` | `launch/test/command_mode_switcher.launch.xml`    | `I3` command_mode_switcher takes every transition between its six modes (30 ordered pairs): each selects only the target's source on `I1` (stubbed here), first with the transition filter on and then off, ends with the target requested, selected and its transition over, and takes at most 50 of the script's ticks (the most and the mean printed). With the autonomous transition held incomplete (the HPC's flag false) it sends no selection; with a selection left unanswered and another mode decided meanwhile it sends none until the answer, and the gate's source does not change; then it goes on to the newer mode |
| `HpcLossScript`             | `host_test_hpc_loss`              | `launch/test/hpc_loss.launch.xml`                 | `N2` si_hpc_supervisor and `I7` together (D1), the HPC scripted. Never seen: no `autonomous`; `I7` is quiet in the stop mode and calls OperateMrm on `N3`'s `EMERGENCY_STOP` and in the autonomous mode. Healthy: no call. Heartbeat stopped: the call follows `N2`'s verdict within the `hpc_loss` budget in P0 cycles; fault and verdict come in one cycle                                                                                                                                                                                                                                                                        |
| `MrmHandlerScript`          | `host_test_mrm_handler`           | `launch/test/mrm_handler_service_path.launch.xml` | `I7` mrm_handler calls OperateMrm on `I6`'s service (stubbed here) when the availability drops `autonomous`, when it goes silent and when `N3`'s mode is `EMERGENCY_STOP`, and cancels when the availability recovers                                                                                                                                                                                                                                                                                                                                                                                                               |
| `MrmServicePathScript`      | `host_test_mrm_service_path`      | `launch/test/mrm_service_path.launch.xml`         | The OperateMrm path from `I7` to `I6` end to end (design V1.0 section 9.3, the phase-1 exit criterion) on `N3`'s `EMERGENCY_STOP`; then `I6`'s command: the acceleration ramps at `target_jerk` to `a_emg` and holds it, the velocity follows, and the steering never moves away from its starting angle and relaxes no faster than `steering_relaxation_rate` (values from `I6`'s parameter file)                                                                                                                                                                                                                                  |
| `RouteStateScript`          | `host_test_route_state`           | `launch/test/route_state.launch.xml`              | `N3` si_state_machine's route state with `I5` stop_mode_operator (issue #142), `N8`'s verdict and `I16`'s vehicle status scripted; `I2` and `I3` are not in the image, so `I5` commands as in the stop mode. In `STANDBY` at standstill the route state is `UNKNOWN` and gear stays `NONE` beyond `I5`'s 1 s hold; braking in `EMERGENCY_STOP` the same; in `SAFE_STOP` at standstill the route state is `UNSET` and gear P comes no earlier than 1 s after the stop; on a new `BLACKOUT` while moving `N3` sends `EMERGENCY_STOP` and `UNKNOWN` in one cycle (the same stamp) and gear P drops and stays dropped                   |
| `StopModeScript`            | `host_test_stop_mode`             | `launch/test/stop_mode.launch.xml`                | `I5` stop_mode_operator alone, `I16` scripted and no localization input: every stop command is a standstill at `stop_hold_acceleration` holding the vehicle's steering angle; gear stays `NONE` while moving and creeping, comes to `P` only after 1 s at standstill with the route unset or arrived, drops on a route set, on moving again and when the vehicle status stops for 1 s                                                                                                                                                                                                                                               |
| `TimeQualityScript`         | `host_test_time_quality`          | `launch/test/time_quality.launch.xml`             | `N12` si_time_quality_monitor alone, the gPTP stack (A2) scripted with offsets from `N12`'s parameter file. Invalid without reports at boot, with no fault; valid on lock at the bound; invalid on an offset beyond it, on a lost sync and on silence, each with `TIME_BASE_INVALID`; valid again on relock                                                                                                                                                                                                                                                                                                                         |

## Running

```bash
source /opt/ros/humble/setup.bash
nros run autoware_safety_island_bringup:host_test_command_mode_decider --expect "command_mode_decider_script: PASS"
nros run autoware_safety_island_bringup:host_test_command_mode_switcher --expect "command_mode_switcher_script: PASS"
nros run autoware_safety_island_bringup:host_test_hpc_loss --expect "hpc_loss_script: PASS"
nros run autoware_safety_island_bringup:host_test_mrm_handler --expect "mrm_handler_script: PASS"
nros run autoware_safety_island_bringup:host_test_mrm_service_path --expect "mrm_service_path_script: PASS"
nros run autoware_safety_island_bringup:host_test_route_state --expect "route_state_script: PASS"
nros run autoware_safety_island_bringup:host_test_time_quality --expect "time_quality_script: PASS"
```
