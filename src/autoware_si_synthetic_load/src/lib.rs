// Copyright 2026 The Autoware Foundation
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! The synthetic loads of the partitions that have no node yet (design V1.0
//! section 9.1, docs/WP0-WP3-SafetyFloor.md section 2.1), and the check that
//! their trace keeps the priority order.
//!
//! One instance per load, named by its `load` parameter, with one timer in one
//! callback group, so `system.toml` binds each instance to its partition's sched
//! task. The instance `load: check` checks the trace of the others. The logic
//! is `si_nodes::synthetic_load`.

#![no_std]

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use core::time::Duration;

use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};
use nros_log::{Logger, log_error, log_info};
use si_hal::Instant;
use si_nodes::StepNode;
use si_nodes::synthetic_load::{
    Edge, Event, LoadConfig, SyntheticLoad, TraceReport, check_priority_order,
};

static LOGGER: Logger = Logger::new("si_synthetic_load");

/// A load: its name (callback group and parameter prefix), its band (0 is
/// P0) and its period, the partition's (design V1.0 section 9.1).
struct Load {
    name: &'static str,
    band: u8,
    period_ms: u64,
}

const LOADS: [Load; 7] = [
    Load {
        name: "p0",
        band: 0,
        period_ms: 10,
    },
    Load {
        name: "p1",
        band: 1,
        period_ms: 20,
    },
    Load {
        name: "p2",
        band: 2,
        period_ms: 50,
    },
    Load {
        name: "p3",
        band: 3,
        period_ms: 25,
    },
    Load {
        name: "p3s",
        band: 4,
        period_ms: 100,
    },
    Load {
        name: "p4",
        band: 5,
        period_ms: 1000,
    },
    // The stand-in for an I10 MPC overrun, in P3 beside the P3 load.
    Load {
        name: "i10",
        band: 3,
        period_ms: 25,
    },
];

const BANDS: [u8; LOADS.len()] = {
    let mut bands = [0; LOADS.len()];
    let mut i = 0;
    while i < LOADS.len() {
        bands[i] = LOADS[i].band;
        i += 1;
    }
    bands
};

/// Index of the P3 loads: the check needs one of them preempted.
const P3_LOADS: [usize; 2] = [3, 6];

const CHECK_PERIOD_MS: u64 = 100;

/// The one callback group of each instance; `system.toml` binds it to the
/// instance's partition.
const GROUP: &str = "load";

static BUSY_US: [AtomicU32; LOADS.len()] = [const { AtomicU32::new(u32::MAX) }; LOADS.len()];
static OVERRUN_EVERY: [AtomicU32; LOADS.len()] = [const { AtomicU32::new(0) }; LOADS.len()];
static OVERRUN_US: [AtomicU32; LOADS.len()] = [const { AtomicU32::new(0) }; LOADS.len()];
static CHECK_AFTER_MS: AtomicU32 = AtomicU32::new(0);

/// The trace: one word per event, in the order the loads recorded them.
/// Bits 0-47 the time in microseconds, 48-55 the load, 56 the edge (1 end),
/// 63 set once written.
const TRACE_LEN: usize = 4096;
static TRACE: [AtomicU64; TRACE_LEN] = [const { AtomicU64::new(0) }; TRACE_LEN];
static TRACE_NEXT: AtomicUsize = AtomicUsize::new(0);
static TRACE_FROZEN: AtomicBool = AtomicBool::new(false);

const WRITTEN: u64 = 1 << 63;
const END: u64 = 1 << 56;
const TIME_MASK: u64 = (1 << 48) - 1;

fn record(load: usize, edge: Edge) {
    if TRACE_FROZEN.load(Ordering::Relaxed) {
        return;
    }
    let slot = TRACE_NEXT.fetch_add(1, Ordering::Relaxed);
    let Some(word) = TRACE.get(slot) else {
        return;
    };
    let edge = if edge == Edge::End { END } else { 0 };
    word.store(
        WRITTEN | edge | ((load as u64) << 48) | (nros::time::now_us() & TIME_MASK),
        Ordering::Relaxed,
    );
}

fn recorded() -> impl Iterator<Item = Event> {
    let len = TRACE_NEXT.load(Ordering::Relaxed).min(TRACE_LEN);
    TRACE[..len].iter().filter_map(|word| {
        let word = word.load(Ordering::Relaxed);
        (word & WRITTEN != 0).then(|| Event {
            load: u8::try_from((word >> 48) & 0xff).unwrap_or(u8::MAX),
            edge: if word & END != 0 {
                Edge::End
            } else {
                Edge::Start
            },
            at_us: word & TIME_MASK,
        })
    })
}

fn burn(busy: Duration) {
    let until =
        nros::time::now_us().saturating_add(u64::try_from(busy.as_micros()).unwrap_or(u64::MAX));
    while nros::time::now_us() < until {
        core::hint::spin_loop();
    }
}

fn param_u32(ctx: &NodeContext<'_>, name: &str) -> Option<u32> {
    ctx.param(name).and_then(|v| v.trim().parse().ok())
}

fn report(report: &TraceReport, recorded: usize) -> bool {
    for (i, load) in LOADS.iter().enumerate() {
        let entry = report.loads[i];
        if BUSY_US[i].load(Ordering::Relaxed) == u32::MAX {
            continue;
        }
        log_info!(
            &LOGGER,
            "load {} band {}: {} activations, preempted {}, period min {} mean {} max {} us",
            load.name,
            load.band,
            entry.activations,
            entry.preempted,
            entry.min_period_us,
            entry.mean_period_us(),
            entry.max_period_us
        );
    }
    let bands_ran = (0..3).all(|i| report.loads[i].activations > 0);
    let p3_preempted = P3_LOADS.iter().any(|&i| report.loads[i].preempted > 0);
    log_info!(
        &LOGGER,
        "trace: {} events, {} inversions, {} unknown, P0-P2 ran {}, P3 preempted {}",
        recorded,
        report.inversions,
        report.unknown,
        bands_ran,
        p3_preempted
    );
    report.inversions == 0 && report.unknown == 0 && bands_ran && p3_preempted
}

/// The node's state: one load per callback group, built on its first
/// activation from the parameters `register` read.
pub struct State {
    loads: [Option<SyntheticLoad>; LOADS.len()],
    checks: u32,
    checked: bool,
}

impl State {
    fn load(&mut self, i: usize) -> &mut SyntheticLoad {
        self.loads[i].get_or_insert_with(|| {
            SyntheticLoad::new(LoadConfig {
                busy: Duration::from_micros(u64::from(BUSY_US[i].load(Ordering::Relaxed))),
                overrun_every: OVERRUN_EVERY[i].load(Ordering::Relaxed),
                overrun: Duration::from_micros(u64::from(OVERRUN_US[i].load(Ordering::Relaxed))),
            })
        })
    }

    fn run(&mut self, i: usize) {
        record(i, Edge::Start);
        let busy = self.load(i).step(&(), Instant::default());
        burn(busy);
        record(i, Edge::End);
    }

    fn check(&mut self) {
        if self.checked {
            return;
        }
        self.checks += 1;
        if u64::from(self.checks) * CHECK_PERIOD_MS
            < u64::from(CHECK_AFTER_MS.load(Ordering::Relaxed))
        {
            return;
        }
        self.checked = true;
        TRACE_FROZEN.store(true, Ordering::Relaxed);
        let recorded_len = TRACE_NEXT.load(Ordering::Relaxed).min(TRACE_LEN);
        let verdict = check_priority_order(&BANDS, recorded());
        if report(&verdict, recorded_len) {
            log_info!(&LOGGER, "priority order: PASS");
        } else {
            log_error!(&LOGGER, "priority order: FAIL");
        }
    }
}

/// The nano-ros component.
pub struct SyntheticLoadNode;

impl Component for SyntheticLoadNode {
    const NAME: &'static str = "si_synthetic_load";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(0, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        nros_log::register_logger(&LOGGER);
        let mut busy = [None; LOADS.len()];
        let mut overrun_every = [0; LOADS.len()];
        let mut overrun_us = [0; LOADS.len()];
        let mut name = [0u8; 32];
        for (i, load) in LOADS.iter().enumerate() {
            busy[i] = param_u32(ctx, key(&mut name, load.name, "_busy_us"));
            overrun_every[i] =
                param_u32(ctx, key(&mut name, load.name, "_overrun_every")).unwrap_or(0);
            overrun_us[i] = param_u32(ctx, key(&mut name, load.name, "_overrun_us")).unwrap_or(0);
        }
        let check_after_ms = param_u32(ctx, "check_after_ms");
        let role = ctx.param("load").map(str::trim).unwrap_or("");
        let mut node = ctx.create_node(NodeOptions::new("si_synthetic_load"))?;
        node.callback_group(GROUP)?;
        if role == "check" {
            let after = check_after_ms.unwrap_or(0);
            CHECK_AFTER_MS.store(after, Ordering::Relaxed);
            let _timer = node.create_timer_for_callback_name(
                "check",
                TimerDuration::from_millis(CHECK_PERIOD_MS),
            )?;
            log_info!(&LOGGER, "Priority-order check after {} ms", after);
            return Ok(());
        }
        let Some((i, load)) = LOADS.iter().enumerate().find(|(_, load)| load.name == role) else {
            log_error!(&LOGGER, "no load named `{}`: the node runs nothing", role);
            return Ok(());
        };
        let busy_us = busy[i].unwrap_or(0);
        BUSY_US[i].store(busy_us, Ordering::Relaxed);
        OVERRUN_EVERY[i].store(overrun_every[i], Ordering::Relaxed);
        OVERRUN_US[i].store(overrun_us[i], Ordering::Relaxed);
        let _timer = node.create_timer_for_callback_name(
            load.name,
            TimerDuration::from_millis(load.period_ms),
        )?;
        log_info!(
            &LOGGER,
            "Load {} up: band {}, period {} ms, busy {} us, overrun {} us every {}",
            load.name,
            load.band,
            load.period_ms,
            busy_us,
            overrun_us[i],
            overrun_every[i]
        );
        Ok(())
    }
}

/// `<prefix><suffix>` in `buf`.
fn key<'b>(buf: &'b mut [u8; 32], prefix: &str, suffix: &str) -> &'b str {
    let len = prefix.len() + suffix.len();
    buf[..prefix.len()].copy_from_slice(prefix.as_bytes());
    buf[prefix.len()..len].copy_from_slice(suffix.as_bytes());
    core::str::from_utf8(&buf[..len]).unwrap_or("")
}

impl ExecutableNode for SyntheticLoadNode {
    type State = State;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        State {
            loads: [const { None }; LOADS.len()],
            checks: 0,
            checked: false,
        }
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, _ctx: &mut CallbackCtx<'_>) {
        let name = callback.as_str();
        if name == "check" {
            state.check();
        } else if let Some(i) = LOADS.iter().position(|load| load.name == name) {
            state.run(i);
        }
    }
}

nros::node!(SyntheticLoadNode);
