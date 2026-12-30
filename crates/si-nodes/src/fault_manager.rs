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

//! `N8` `si_fault_manager`: the single fault verdict (design V1.0 sections
//! 6.1 and 8.5, WP0-WP3-SafetyFloor.md section 4).
//!
//! The node is a hub built interface-first (PLAN-S32Z2.md section 2.3): all
//! thirteen source ports are declared in [`PORTS`], and a port whose producer
//! does not exist yet is a row with `connected: false`. A report from such a
//! port is refused, so it never sets a verdict.
//!
//! - **Fault tree and reaction table.** [`REACTION_TABLE`] is data: which
//!   port may raise which code, and the reaction it demands. The tree is an
//!   OR over its rows: the verdict is the most severe raised row, ties going
//!   to the port that comes first in [`PORTS`].
//! - **FSI line.** The on-SoC `SOC_ERROR` line (A12, section 8.5) is a level,
//!   not a message. It is read first on every step and cannot be crowded out
//!   by reports, and it wins every tie: it is the highest-priority source.
//!   The step runs on the line's edge, so its verdict leaves on that step.
//! - **Latching.** A raised row stays raised for the drive cycle. Leaving a
//!   reaction is `N3`'s decision (the hand-back edge, section 3.2), never a
//!   fault that went quiet.
//! - **DTCs.** Each raise updates the code's [`Dtc`]; the step returns the
//!   changed entries and the platform persists them through
//!   [`si_core::DtcStore`]. A `SENSING_BLACKOUT` entry names the
//!   lower-ranked sensors that were still valid (section 6.1, `N8`).

use core::cmp::Reverse;

use si_core::{Dtc, DtcTable, FaultCode, Sensor, SensorSet};
use si_hal::Instant;

use crate::StepNode;

/// A fault source of `N8` (PLAN-S32Z2.md section 2.2, level L5, plus the FSI
/// line).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Port {
    /// The on-SoC FSI `SOC_ERROR` line (A12).
    Fsi,
    /// `N1` `si_safety_gateway` (B15).
    N1,
    /// `N2` `si_hpc_supervisor` (D3).
    N2,
    /// `N9` `si_actuator_supervisor` (D22).
    N9,
    /// `N17` `si_sensor_health` (C20).
    N17,
    /// `N4` `si_vehicle_state_estimator`, the odometry cross-check (no
    /// catalogue edge: its note 7 names no odometry arbiter).
    N4,
    /// `I9` trajectory follower, the nominal controller's failed solve (no
    /// catalogue edge: issue #157 adds it).
    I9,
    /// `N16` `si_safety_world_model` (C19).
    N16,
    /// `I19` autonomous emergency braking, `/diagnostics` ERROR (C21).
    I19,
    /// `I20` collision detector, `/diagnostics` ERROR (C22).
    I20,
    /// `N5` `si_corridor_monitor`, lateral containment (D6).
    N5,
    /// `I8` trajectory validator, validation reject (D18).
    I8,
    /// `N21` RCC link and `N23` local control port, security and link
    /// events (design V1.0 section 6.6).
    N21N23,
}

/// One declared source port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortRow {
    /// The port.
    pub port: Port,
    /// The producer's design id.
    pub producer: &'static str,
    /// The `FaultEvent.source` numbers the port accepts; empty for the FSI
    /// line, which is not a message.
    pub sources: &'static [u16],
    /// The edge of the message-flow catalogue; empty where it has no row.
    pub edge: &'static str,
    /// True when the producer exists in this work package.
    pub connected: bool,
}

/// Every source port, highest priority first.
pub const PORTS: [PortRow; 13] = [
    PortRow {
        port: Port::Fsi,
        producer: "FSI",
        sources: &[],
        edge: "A12",
        connected: true,
    },
    PortRow {
        port: Port::N1,
        producer: "N1",
        sources: &[1],
        edge: "B15",
        connected: true,
    },
    PortRow {
        port: Port::N2,
        producer: "N2",
        sources: &[2],
        edge: "D3",
        connected: true,
    },
    PortRow {
        port: Port::N9,
        producer: "N9",
        sources: &[9],
        edge: "D22",
        connected: true,
    },
    PortRow {
        port: Port::N17,
        producer: "N17",
        sources: &[17],
        edge: "C20",
        connected: true,
    },
    PortRow {
        port: Port::N4,
        producer: "N4",
        sources: &[4],
        edge: "",
        connected: true,
    },
    PortRow {
        port: Port::I9,
        producer: "I9",
        sources: &[109],
        edge: "",
        connected: true,
    },
    PortRow {
        port: Port::N16,
        producer: "N16",
        sources: &[16],
        edge: "C19",
        connected: false,
    },
    PortRow {
        port: Port::I19,
        producer: "I19",
        sources: &[119],
        edge: "C21",
        connected: false,
    },
    PortRow {
        port: Port::I20,
        producer: "I20",
        sources: &[120],
        edge: "C22",
        connected: false,
    },
    PortRow {
        port: Port::N5,
        producer: "N5",
        sources: &[5],
        edge: "D6",
        connected: false,
    },
    PortRow {
        port: Port::I8,
        producer: "I8",
        sources: &[108],
        edge: "D18",
        connected: false,
    },
    PortRow {
        port: Port::N21N23,
        producer: "N21/N23",
        sources: &[21, 23],
        edge: "",
        connected: false,
    },
];

/// `FaultVerdict.severity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Severity {
    /// `SEVERITY_NONE`.
    None = 0,
    /// `SEVERITY_DEGRADE`.
    Degrade = 1,
    /// `SEVERITY_HPC_LOST`.
    HpcLost = 2,
    /// `SEVERITY_BLACKOUT`: the B4 severity.
    Blackout = 3,
}

impl Severity {
    /// The number on the wire.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// What a raised row demands of `N3` (design V1.0 sections 3.2 and 5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reaction {
    /// Kept in the DTC store only; the verdict does not move. A single
    /// rejected frame changes no behaviour (WP0-WP3-SafetyFloor.md section
    /// 5, corrupted HPC traffic).
    Record,
    /// Cooperative degradation with the HPC still driving (B1).
    Degrade,
    /// The island takes authority: the B2 hold, or the bounded stop while
    /// B2's guard is false.
    TakeAuthority,
    /// B4, the emergency stop where the vehicle stands. Distinct from the
    /// in-lane stop B3 degrades to, which gets its own code and row with
    /// the pull-over (WP6).
    EmergencyStop,
}

impl Reaction {
    /// The verdict severity the reaction is published as.
    #[must_use]
    pub const fn severity(self) -> Severity {
        match self {
            Self::Record => Severity::None,
            Self::Degrade => Severity::Degrade,
            Self::TakeAuthority => Severity::HpcLost,
            Self::EmergencyStop => Severity::Blackout,
        }
    }
}

/// One leaf of the fault tree: a code a port may raise, and its reaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReactionRow {
    /// The fault.
    pub code: FaultCode,
    /// The port allowed to raise it.
    pub port: Port,
    /// What it demands.
    pub reaction: Reaction,
}

/// The fault tree and reaction table of WP3. PROVISIONAL reactions are
/// marked; the rest follow design V1.0 sections 3.1 and 3.2 directly.
pub const REACTION_TABLE: [ReactionRow; 10] = [
    // Section 8.5: an HPC hardware fault or watchdog expiry, the
    // sub-millisecond path to the same reaction as a lost heartbeat.
    // PROVISIONAL.
    ReactionRow {
        code: FaultCode::FsiSocError,
        port: Port::Fsi,
        reaction: Reaction::TakeAuthority,
    },
    // Section 8.4: a rejected frame is a safety event, not a behaviour
    // change; too many of them starve N2, which reports the loss.
    ReactionRow {
        code: FaultCode::E2eVerifyFail,
        port: Port::N1,
        reaction: Reaction::Record,
    },
    // Section 6.1, N12: age checks cannot be trusted. PROVISIONAL.
    ReactionRow {
        code: FaultCode::TimeBaseInvalid,
        port: Port::N1,
        reaction: Reaction::Degrade,
    },
    // Sections 3.1 B2 and 3.2: the executor of every B1 rung is gone.
    ReactionRow {
        code: FaultCode::HpcLivenessLost,
        port: Port::N2,
        reaction: Reaction::TakeAuthority,
    },
    // The HPC's commands are out of contract: they cannot be followed.
    // PROVISIONAL (section 3.2 sends a non-compliant HPC to B3).
    ReactionRow {
        code: FaultCode::HpcCommandInvalid,
        port: Port::N2,
        reaction: Reaction::TakeAuthority,
    },
    // Section 3.1 B4: entered directly on N9.
    ReactionRow {
        code: FaultCode::ActuatorNotTracking,
        port: Port::N9,
        reaction: Reaction::EmergencyStop,
    },
    // Section 3.1 B4: the camera is lost.
    ReactionRow {
        code: FaultCode::SensingBlackout,
        port: Port::N17,
        reaction: Reaction::EmergencyStop,
    },
    // Section 8.1: the island uses N4 alone; the HPC plans on a pose the
    // island does not confirm. PROVISIONAL (the design names no reaction).
    ReactionRow {
        code: FaultCode::OdometryDiverged,
        port: Port::N4,
        reaction: Reaction::Degrade,
    },
    // Section 4.2: the nominal tier failed its solve; I2 selects the
    // fallback tier on the degrade (issue #157). I9 keeps Autoware's stop
    // command as its local reaction.
    ReactionRow {
        code: FaultCode::NominalControllerFailed,
        port: Port::I9,
        reaction: Reaction::Degrade,
    },
    // Section 10.3 Exit C draws the same declaration from N16 (catalogue
    // note 6); declared, no producer yet.
    ReactionRow {
        code: FaultCode::SensingBlackout,
        port: Port::N16,
        reaction: Reaction::EmergencyStop,
    },
];

const ROWS: usize = REACTION_TABLE.len();

/// The most reports one step takes. The package steps on every report, so
/// more than one arrives per step only when callbacks queue.
pub const MAX_REPORTS: usize = 8;

/// One `FaultEvent`, as far as `N8` reads it. Its severity field is not read:
/// the reaction table is the single source of severities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaultReport {
    /// `FaultEvent.source`.
    pub source: u16,
    /// `FaultEvent.code`.
    pub code: u32,
}

/// What one step reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FaultManagerInput {
    /// The FSI `SOC_ERROR` line is asserted.
    pub fsi_soc_error: bool,
    /// The reports received since the previous step, oldest first.
    pub reports: [Option<FaultReport>; MAX_REPORTS],
    /// The newest `SensorValidity.valid` per sensor (indexed by
    /// [`Sensor`]) received since the previous step.
    pub sensor_validity: [Option<bool>; Sensor::ALL.len()],
}

/// `FaultVerdict`, without its stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// The reaction's severity.
    pub severity: Severity,
    /// The code of the row that set it; [`FaultCode::None`] when nothing is
    /// raised.
    pub code: FaultCode,
}

impl Verdict {
    /// No fault.
    pub const NONE: Self = Self {
        severity: Severity::None,
        code: FaultCode::None,
    };
}

/// Why a report set nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No port accepts its source number.
    UnknownSource,
    /// Its port is declared but has no producer yet.
    Unconnected,
    /// Its port may not raise its code.
    NotInTree,
}

/// What one step produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaultManagerOutput {
    /// The verdict, published every step.
    pub verdict: Verdict,
    /// The verdict differs from the previous step's.
    pub changed: bool,
    /// The DTC entries this step changed, for the platform to persist.
    pub dtc_updates: [Option<Dtc>; MAX_REPORTS + 1],
    /// The reports this step refused, in input order.
    pub refused: [Option<(FaultReport, Refusal)>; MAX_REPORTS],
}

/// The `N8` logic.
#[derive(Clone, Debug)]
pub struct FaultManager {
    raised: [bool; ROWS],
    valid_sensors: SensorSet,
    dtcs: DtcTable,
    verdict: Verdict,
}

impl Default for FaultManager {
    fn default() -> Self {
        Self::new(DtcTable::new())
    }
}

impl FaultManager {
    /// The node at boot, with the DTCs the platform read back.
    #[must_use]
    pub fn new(stored: DtcTable) -> Self {
        Self {
            raised: [false; ROWS],
            valid_sensors: SensorSet::EMPTY,
            dtcs: stored.for_new_cycle(),
            verdict: Verdict::NONE,
        }
    }

    /// The DTC table as it stands.
    #[must_use]
    pub const fn dtcs(&self) -> &DtcTable {
        &self.dtcs
    }

    /// The verdict after the last step.
    #[must_use]
    pub const fn verdict(&self) -> Verdict {
        self.verdict
    }

    fn raise(&mut self, row: usize, source: u16, now: Instant, updates: &mut Updates) {
        if self.raised[row] {
            return;
        }
        self.raised[row] = true;
        let code = REACTION_TABLE[row].code;
        let alive_sensors = if code == FaultCode::SensingBlackout {
            self.valid_sensors.without(Sensor::Camera)
        } else {
            SensorSet::EMPTY
        };
        let previous = self.dtcs.get(code).copied();
        if previous.is_some_and(|dtc| dtc.active) {
            return;
        }
        let dtc = Dtc {
            code,
            source,
            occurrences: previous.map_or(1, |dtc| dtc.occurrences.saturating_add(1)),
            active: true,
            alive_sensors,
            last_raised_ns: now.as_nanos(),
        };
        self.dtcs.put(dtc);
        updates.push(dtc);
    }

    fn take_report(
        &mut self,
        report: FaultReport,
        port: &PortRow,
        now: Instant,
        updates: &mut Updates,
    ) -> Result<(), Refusal> {
        if !port.connected {
            return Err(Refusal::Unconnected);
        }
        let row = REACTION_TABLE
            .iter()
            .position(|row| row.port == port.port && row.code.as_u32() == report.code)
            .ok_or(Refusal::NotInTree)?;
        self.raise(row, report.source, now, updates);
        Ok(())
    }

    fn evaluate(&self) -> Verdict {
        REACTION_TABLE
            .iter()
            .enumerate()
            .filter(|(index, row)| self.raised[*index] && row.reaction.severity() > Severity::None)
            .min_by_key(|(index, row)| {
                (
                    Reverse(row.reaction.severity()),
                    port_priority(row.port),
                    *index,
                )
            })
            .map_or(Verdict::NONE, |(_, row)| Verdict {
                severity: row.reaction.severity(),
                code: row.code,
            })
    }
}

fn port_priority(port: Port) -> usize {
    PORTS
        .iter()
        .position(|row| row.port == port)
        .unwrap_or(PORTS.len())
}

fn port_of_source(source: u16) -> Option<&'static PortRow> {
    PORTS.iter().find(|row| row.sources.contains(&source))
}

struct Updates {
    entries: [Option<Dtc>; MAX_REPORTS + 1],
    len: usize,
}

impl Updates {
    const fn new() -> Self {
        Self {
            entries: [None; MAX_REPORTS + 1],
            len: 0,
        }
    }

    fn push(&mut self, dtc: Dtc) {
        if let Some(slot) = self.entries.get_mut(self.len) {
            *slot = Some(dtc);
            self.len += 1;
        }
    }
}

impl StepNode for FaultManager {
    type Input = FaultManagerInput;
    type Output = FaultManagerOutput;

    fn step(&mut self, input: &Self::Input, now: Instant) -> Self::Output {
        for (sensor, valid) in Sensor::ALL.iter().zip(input.sensor_validity) {
            match valid {
                Some(true) => self.valid_sensors = self.valid_sensors.with(*sensor),
                Some(false) => self.valid_sensors = self.valid_sensors.without(*sensor),
                None => {}
            }
        }

        let mut updates = Updates::new();
        if input.fsi_soc_error {
            let row = REACTION_TABLE
                .iter()
                .position(|row| row.port == Port::Fsi)
                .unwrap_or(0);
            self.raise(row, 0, now, &mut updates);
        }

        let mut refused = [None; MAX_REPORTS];
        for port in &PORTS {
            for (report, slot) in input.reports.iter().zip(refused.iter_mut()) {
                if let Some(report) = report.filter(|r| port.sources.contains(&r.source)) {
                    *slot = self
                        .take_report(report, port, now, &mut updates)
                        .err()
                        .map(|why| (report, why));
                }
            }
        }
        for (report, slot) in input.reports.iter().zip(refused.iter_mut()) {
            if let Some(report) = report.filter(|r| port_of_source(r.source).is_none()) {
                *slot = Some((report, Refusal::UnknownSource));
            }
        }

        let verdict = self.evaluate();
        let changed = verdict != self.verdict;
        self.verdict = verdict;
        FaultManagerOutput {
            verdict,
            changed,
            dtc_updates: updates.entries,
            refused,
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use alloc::vec::Vec;

    use si_core::{Dtc, DtcTable, FaultCode, Sensor, SensorSet, WP3_FAULT_CODES};
    use si_hal::Instant;

    use super::{
        FaultManager, FaultManagerInput, FaultManagerOutput, FaultReport, MAX_REPORTS, PORTS, Port,
        REACTION_TABLE, Reaction, Refusal, Severity, Verdict,
    };
    use crate::StepNode;

    const fn ms(ms: u64) -> Instant {
        Instant::from_nanos(ms * 1_000_000)
    }

    fn report(source: u16, code: FaultCode) -> FaultReport {
        FaultReport {
            source,
            code: code.as_u32(),
        }
    }

    fn with_reports(reports: &[FaultReport]) -> FaultManagerInput {
        let mut input = FaultManagerInput::default();
        for (slot, report) in input.reports.iter_mut().zip(reports) {
            *slot = Some(*report);
        }
        input
    }

    fn updates(output: &FaultManagerOutput) -> impl Iterator<Item = &Dtc> {
        output.dtc_updates.iter().flatten()
    }

    fn source_of(port: Port) -> Option<u16> {
        PORTS
            .iter()
            .find(|row| row.port == port)
            .and_then(|row| row.sources.first().copied())
    }

    /// The reaction table as WP0-WP3-SafetyFloor.md section 4 and design
    /// V1.0 sections 3.1, 3.2 and 8.5 give it, written out independently of
    /// `REACTION_TABLE`: code, port, verdict severity, port connected.
    const EXPECTED: [(FaultCode, Port, Severity, bool); 10] = [
        (FaultCode::FsiSocError, Port::Fsi, Severity::HpcLost, true),
        (FaultCode::E2eVerifyFail, Port::N1, Severity::None, true),
        (
            FaultCode::TimeBaseInvalid,
            Port::N1,
            Severity::Degrade,
            true,
        ),
        (
            FaultCode::HpcLivenessLost,
            Port::N2,
            Severity::HpcLost,
            true,
        ),
        (
            FaultCode::HpcCommandInvalid,
            Port::N2,
            Severity::HpcLost,
            true,
        ),
        (
            FaultCode::ActuatorNotTracking,
            Port::N9,
            Severity::Blackout,
            true,
        ),
        (
            FaultCode::SensingBlackout,
            Port::N17,
            Severity::Blackout,
            true,
        ),
        (
            FaultCode::OdometryDiverged,
            Port::N4,
            Severity::Degrade,
            true,
        ),
        (
            FaultCode::NominalControllerFailed,
            Port::I9,
            Severity::Degrade,
            true,
        ),
        (
            FaultCode::SensingBlackout,
            Port::N16,
            Severity::Blackout,
            false,
        ),
    ];

    #[test]
    fn the_table_is_the_expected_one() {
        assert_eq!(REACTION_TABLE.len(), EXPECTED.len());
        for (row, (code, port, severity, _)) in REACTION_TABLE.iter().zip(EXPECTED) {
            assert_eq!(
                (row.code, row.port, row.reaction.severity()),
                (code, port, severity)
            );
        }
    }

    #[test]
    fn every_row_of_the_reaction_table() {
        for (code, port, severity, connected) in EXPECTED {
            let mut node = FaultManager::default();
            let input = match source_of(port) {
                Some(source) => with_reports(&[report(source, code)]),
                None => FaultManagerInput {
                    fsi_soc_error: true,
                    ..FaultManagerInput::default()
                },
            };
            let output = node.step(&input, ms(10));
            let name = code.name();
            if !connected {
                assert_eq!(output.verdict, Verdict::NONE, "{name} from {port:?}");
                assert_eq!(updates(&output).count(), 0, "{name} from {port:?}");
                continue;
            }
            let expected = if severity == Severity::None {
                Verdict::NONE
            } else {
                Verdict { severity, code }
            };
            assert_eq!(output.verdict, expected, "{name}");
            assert_eq!(output.changed, expected != Verdict::NONE, "{name}");
            let dtc = updates(&output).next().expect("a DTC per raise");
            assert_eq!((dtc.code, dtc.occurrences, dtc.active), (code, 1, true));
            assert_eq!(dtc.last_raised_ns, ms(10).as_nanos());
            assert!(output.refused.iter().all(Option::is_none), "{name}");
        }
    }

    #[test]
    fn every_wp3_code_has_a_connected_row_from_its_reporter() {
        for code in WP3_FAULT_CODES {
            let connected: Vec<_> = REACTION_TABLE
                .iter()
                .filter(|row| row.code == code)
                .filter_map(|row| PORTS.iter().find(|port| port.port == row.port))
                .filter(|port| port.connected)
                .collect();
            assert_eq!(connected.len(), 1, "{}", code.name());
            assert_eq!(connected[0].producer, code.reporter(), "{}", code.name());
            assert_eq!(connected[0].edge, code.edge(), "{}", code.name());
        }
    }

    #[test]
    fn rows_are_unique_and_name_declared_ports() {
        for (index, row) in REACTION_TABLE.iter().enumerate() {
            assert!(PORTS.iter().any(|port| port.port == row.port));
            assert!(
                REACTION_TABLE[..index]
                    .iter()
                    .all(|earlier| (earlier.code, earlier.port) != (row.code, row.port))
            );
        }
    }

    #[test]
    fn all_thirteen_ports_are_declared_seven_connected() {
        assert_eq!(PORTS.len(), 13);
        let connected: Vec<_> = PORTS
            .iter()
            .filter(|p| p.connected)
            .map(|p| p.producer)
            .collect();
        assert_eq!(connected, ["FSI", "N1", "N2", "N9", "N17", "N4", "I9"]);
        let mut sources: Vec<u16> = PORTS
            .iter()
            .flat_map(|p| p.sources.iter().copied())
            .collect();
        let count = sources.len();
        sources.sort_unstable();
        sources.dedup();
        assert_eq!(sources.len(), count, "a source number names two ports");
    }

    #[test]
    fn a_code_has_one_reaction_and_the_blackout_is_b4() {
        for row in &REACTION_TABLE {
            let same_code = REACTION_TABLE.iter().filter(|other| other.code == row.code);
            assert!(
                same_code
                    .into_iter()
                    .all(|other| other.reaction == row.reaction)
            );
        }
        let blackout: Vec<_> = REACTION_TABLE
            .iter()
            .filter(|row| row.code == FaultCode::SensingBlackout)
            .map(|row| row.reaction)
            .collect();
        assert!(blackout.iter().all(|r| *r == Reaction::EmergencyStop));
    }

    #[test]
    fn an_unconnected_port_never_produces_a_verdict() {
        let mut node = FaultManager::default();
        let mut t = 0;
        for port in PORTS.iter().filter(|p| !p.connected) {
            for source in port.sources {
                for code in 0..=16 {
                    t += 10;
                    let output = node.step(
                        &with_reports(&[FaultReport {
                            source: *source,
                            code,
                        }]),
                        ms(t),
                    );
                    assert_eq!(
                        output.verdict,
                        Verdict::NONE,
                        "{} code {code}",
                        port.producer
                    );
                    assert!(!output.changed);
                    assert_eq!(updates(&output).count(), 0);
                    assert_eq!(
                        output.refused[0].map(|(_, why)| why),
                        Some(Refusal::Unconnected)
                    );
                }
            }
        }
        assert_eq!(node.dtcs().iter().count(), 0);
    }

    #[test]
    fn an_unknown_source_or_a_code_outside_the_tree_sets_nothing() {
        let mut node = FaultManager::default();
        let output = node.step(
            &with_reports(&[
                report(42, FaultCode::SensingBlackout),
                report(2, FaultCode::SensingBlackout),
                report(17, FaultCode::HpcLivenessLost),
                FaultReport {
                    source: 9,
                    code: 99,
                },
            ]),
            ms(10),
        );
        assert_eq!(output.verdict, Verdict::NONE);
        let why: Vec<_> = output
            .refused
            .iter()
            .flatten()
            .map(|(_, why)| *why)
            .collect();
        assert_eq!(
            why,
            [
                Refusal::UnknownSource,
                Refusal::NotInTree,
                Refusal::NotInTree,
                Refusal::NotInTree
            ]
        );
    }

    #[test]
    fn the_fsi_line_sets_the_verdict_on_the_step_it_is_read() {
        let mut node = FaultManager::default();
        node.step(&FaultManagerInput::default(), ms(10));
        let output = node.step(
            &FaultManagerInput {
                fsi_soc_error: true,
                ..FaultManagerInput::default()
            },
            ms(10),
        );
        assert!(output.changed);
        assert_eq!(output.verdict.code, FaultCode::FsiSocError);
    }

    #[test]
    fn the_fsi_line_wins_a_tie_and_is_never_crowded_out() {
        let mut node = FaultManager::default();
        let liveness = report(2, FaultCode::HpcLivenessLost);
        let mut input = with_reports(&[liveness; MAX_REPORTS]);
        input.fsi_soc_error = true;
        let output = node.step(&input, ms(10));
        assert_eq!(
            output.verdict,
            Verdict {
                severity: Severity::HpcLost,
                code: FaultCode::FsiSocError
            }
        );

        let mut node = FaultManager::default();
        assert_eq!(
            node.step(&with_reports(&[liveness]), ms(10)).verdict.code,
            FaultCode::HpcLivenessLost
        );
        let output = node.step(
            &FaultManagerInput {
                fsi_soc_error: true,
                ..FaultManagerInput::default()
            },
            ms(11),
        );
        assert!(output.changed);
        assert_eq!(output.verdict.code, FaultCode::FsiSocError);
    }

    #[test]
    fn b4_outranks_the_fsi_line() {
        let mut node = FaultManager::default();
        let mut input = with_reports(&[report(17, FaultCode::SensingBlackout)]);
        input.fsi_soc_error = true;
        let output = node.step(&input, ms(10));
        assert_eq!(
            output.verdict,
            Verdict {
                severity: Severity::Blackout,
                code: FaultCode::SensingBlackout
            }
        );
    }

    #[test]
    fn a_raised_fault_stays_for_the_drive_cycle() {
        let mut node = FaultManager::default();
        node.step(
            &with_reports(&[report(2, FaultCode::HpcLivenessLost)]),
            ms(10),
        );
        for t in (20..2_000).step_by(10) {
            let output = node.step(&FaultManagerInput::default(), ms(t));
            assert_eq!(output.verdict.code, FaultCode::HpcLivenessLost);
            assert!(!output.changed);
            assert_eq!(updates(&output).count(), 0);
        }
    }

    #[test]
    fn a_failed_nominal_solve_degrades_for_the_drive_cycle() {
        let mut node = FaultManager::default();
        let failed = report(109, FaultCode::NominalControllerFailed);
        let output = node.step(&with_reports(&[failed]), ms(10));
        let degrade = Verdict {
            severity: Severity::Degrade,
            code: FaultCode::NominalControllerFailed,
        };
        assert_eq!(output.verdict, degrade);
        assert!(output.changed);
        let dtc = updates(&output).next().expect("a DTC for the raise");
        assert_eq!(
            (dtc.code, dtc.source, dtc.occurrences, dtc.active),
            (FaultCode::NominalControllerFailed, 109, 1, true)
        );

        for t in (20..2_000).step_by(10) {
            let output = node.step(&FaultManagerInput::default(), ms(t));
            assert_eq!(output.verdict, degrade);
            assert!(!output.changed);
        }
        let again = node.step(&with_reports(&[failed]), ms(2_000));
        assert_eq!(again.verdict, degrade);
        assert_eq!(updates(&again).count(), 0, "once per drive cycle");

        let output = node.step(
            &with_reports(&[report(2, FaultCode::HpcLivenessLost)]),
            ms(2_010),
        );
        assert_eq!(output.verdict.code, FaultCode::HpcLivenessLost);
    }

    #[test]
    fn only_i9_raises_a_failed_nominal_solve() {
        let mut node = FaultManager::default();
        let output = node.step(
            &with_reports(&[
                report(4, FaultCode::NominalControllerFailed),
                report(109, FaultCode::OdometryDiverged),
            ]),
            ms(10),
        );
        assert_eq!(output.verdict, Verdict::NONE);
        let why: Vec<_> = output
            .refused
            .iter()
            .flatten()
            .map(|(_, why)| *why)
            .collect();
        assert_eq!(why, [Refusal::NotInTree, Refusal::NotInTree]);
    }

    #[test]
    fn a_more_severe_fault_takes_over_and_a_lesser_one_does_not() {
        let mut node = FaultManager::default();
        let output = node.step(
            &with_reports(&[report(1, FaultCode::TimeBaseInvalid)]),
            ms(10),
        );
        assert_eq!(output.verdict.severity, Severity::Degrade);
        let output = node.step(
            &with_reports(&[report(9, FaultCode::ActuatorNotTracking)]),
            ms(20),
        );
        assert_eq!(output.verdict.code, FaultCode::ActuatorNotTracking);
        let output = node.step(
            &with_reports(&[report(2, FaultCode::HpcLivenessLost)]),
            ms(30),
        );
        assert_eq!(output.verdict.code, FaultCode::ActuatorNotTracking);
        assert!(!output.changed);
        assert_eq!(
            updates(&output).count(),
            1,
            "the lesser fault is still recorded"
        );
    }

    #[test]
    fn a_blackout_record_names_the_lower_ranked_sensors_still_alive() {
        let mut node = FaultManager::default();
        let mut input = FaultManagerInput::default();
        input.sensor_validity[Sensor::Camera as usize] = Some(true);
        input.sensor_validity[Sensor::Radar as usize] = Some(true);
        input.sensor_validity[Sensor::Ultrasonic as usize] = Some(true);
        node.step(&input, ms(10));
        let mut input = with_reports(&[report(17, FaultCode::SensingBlackout)]);
        input.sensor_validity[Sensor::Camera as usize] = Some(false);
        input.sensor_validity[Sensor::Ultrasonic as usize] = Some(false);
        let output = node.step(&input, ms(20));
        let dtc = updates(&output).next().expect("blackout recorded");
        assert_eq!(dtc.alive_sensors, SensorSet::EMPTY.with(Sensor::Radar));
    }

    #[test]
    fn other_records_name_no_sensors() {
        let mut node = FaultManager::default();
        let mut input = with_reports(&[report(9, FaultCode::ActuatorNotTracking)]);
        input.sensor_validity[Sensor::Radar as usize] = Some(true);
        let output = node.step(&input, ms(10));
        assert_eq!(
            updates(&output).next().map(|dtc| dtc.alive_sensors),
            Some(SensorSet::EMPTY)
        );
    }

    #[test]
    fn dtcs_carry_over_into_the_next_drive_cycle() {
        let mut node = FaultManager::default();
        let mut stored = DtcTable::new();
        let output = node.step(
            &with_reports(&[report(1, FaultCode::E2eVerifyFail)]),
            ms(10),
        );
        for dtc in updates(&output) {
            stored.put(*dtc);
        }
        let again = node.step(
            &with_reports(&[report(1, FaultCode::E2eVerifyFail)]),
            ms(20),
        );
        assert_eq!(updates(&again).count(), 0, "once per drive cycle");

        let mut node = FaultManager::new(stored);
        let restored = node
            .dtcs()
            .get(FaultCode::E2eVerifyFail)
            .copied()
            .expect("restored");
        assert!(!restored.active);
        assert_eq!(restored.occurrences, 1);
        assert_eq!(
            node.step(&FaultManagerInput::default(), ms(10)).verdict,
            Verdict::NONE
        );
        let output = node.step(
            &with_reports(&[report(1, FaultCode::E2eVerifyFail)]),
            ms(30),
        );
        let dtc = updates(&output).next().expect("raised again");
        assert_eq!((dtc.occurrences, dtc.active), (2, true));
        assert_eq!(dtc.last_raised_ns, ms(30).as_nanos());
    }
}
