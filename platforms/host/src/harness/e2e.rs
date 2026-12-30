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

//! SI-E2E/A and /B as the bringup configures them (design V1.0 section 8.4,
//! `docs/design/e2e-configuration.md`), and the receive-side verdict on one
//! frame.
//!
//! [`E2eConfig::bringup`] reads the profile of every interface row from the
//! bringup's `config/e2e.yaml`, the Data ID and rate of every section 8.1 and
//! 8.2 row from `launch/interfaces.contract.yaml` (the section 8.3 Data IDs
//! from `e2e.yaml`), and the age limit of a section 8.1 row from the
//! `max_latency` its subscribers state in `launch/nodes/`. Nothing here
//! restates them.
//!
//! [`E2eCheck`] is the verdict a receiver reaches on one frame: nano-ros's
//! companion frame check (Data ID, CRC, length, counter, and age against the
//! subscriber's `max_latency`, as `nros_rmw::companion` states them). It is
//! the harness's model of that verdict, run against the section 8.4 threat
//! table; `N1` reports every verdict it does not pass.

use core::time::Duration;
use std::path::Path;
use std::sync::OnceLock;

use yaml_rust2::{Yaml, YamlLoader};

use super::Delivery;

const E2E_CONFIG: &str =
    include_str!("../../../../src/autoware_safety_island_bringup/config/e2e.yaml");
const INTERFACES: &str =
    include_str!("../../../../src/autoware_safety_island_bringup/launch/interfaces.contract.yaml");
const NODE_CONTRACTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../src/autoware_safety_island_bringup/launch/nodes"
);

/// End-to-end protection profile of an interface row (design V1.0 section
/// 8.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum E2eProfile {
    /// SI-E2E/A: Ethernet, variable length.
    A,
    /// SI-E2E/B: compact status and CAN FD.
    B,
}

/// The section of design V1.0 an interface row belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Section 8.1, HPC to island.
    HpcToIsland,
    /// Section 8.2, island to HPC.
    IslandToHpc,
    /// Section 8.3, island and actuator gateway.
    ActuatorGateway,
}

/// One interface row of design V1.0 sections 8.1-8.3.
#[derive(Clone, Debug, PartialEq)]
pub struct E2eInterface {
    /// The topic.
    pub topic: String,
    /// The section of the row.
    pub direction: Direction,
    /// The edge of the message-flow catalogue.
    pub edge: String,
    /// The protection profile.
    pub profile: E2eProfile,
    /// The Data ID bound to the interface.
    pub data_id: u16,
    /// The publication period, from the topic's rate in
    /// `interfaces.contract.yaml` (section 8.1 rows only).
    pub period: Option<Duration>,
    /// The age limit, the `max_latency` of the row's subscribers (section 8.1
    /// rows only; `None` while no node of the island subscribes the row).
    pub age_limit: Option<Duration>,
}

/// The bringup's E2E configuration.
#[derive(Clone, Debug)]
pub struct E2eConfig {
    carrier_data_id: bool,
    interfaces: Vec<E2eInterface>,
}

impl E2eConfig {
    /// The configuration of `autoware_safety_island_bringup`.
    ///
    /// # Panics
    ///
    /// If `config/e2e.yaml`, `interfaces.contract.yaml` or a node contract
    /// is malformed; `scripts/check_e2e.py` checks that they agree.
    pub fn bringup() -> &'static Self {
        static CONFIG: OnceLock<E2eConfig> = OnceLock::new();
        CONFIG.get_or_init(|| {
            let mut contracts = Vec::new();
            let entries = std::fs::read_dir(Path::new(NODE_CONTRACTS))
                .unwrap_or_else(|error| panic!("{NODE_CONTRACTS}: {error}"));
            for entry in entries {
                let path = entry.expect("a directory entry").path();
                if path.to_string_lossy().ends_with(".contract.yaml") {
                    contracts.push(
                        std::fs::read_to_string(&path)
                            .unwrap_or_else(|error| panic!("{}: {error}", path.display())),
                    );
                }
            }
            let contracts: Vec<&str> = contracts.iter().map(String::as_str).collect();
            Self::parse(E2E_CONFIG, INTERFACES, &contracts)
                .unwrap_or_else(|error| panic!("the bringup's E2E configuration: {error}"))
        })
    }

    /// Parse `config` (an `e2e.yaml`) with the Data IDs and rates of
    /// `interfaces` (an `interfaces.contract.yaml`) and the age limits the
    /// subscribers of `node_contracts` state.
    ///
    /// # Errors
    ///
    /// A description of the first malformed or missing entry.
    pub fn parse(config: &str, interfaces: &str, node_contracts: &[&str]) -> Result<Self, String> {
        let config = load(config)?;
        let interfaces = load(interfaces)?;
        let contracts = node_contracts
            .iter()
            .map(|text| load(text))
            .collect::<Result<Vec<_>, _>>()?;
        let carrier_data_id = config["carrier"]["data_id"]
            .as_bool()
            .ok_or("carrier.data_id is not a boolean")?;
        let mut rows = Vec::new();
        for (group, direction) in [
            ("hpc_to_island", Direction::HpcToIsland),
            ("island_to_hpc", Direction::IslandToHpc),
            ("actuator_gateway", Direction::ActuatorGateway),
        ] {
            let group_rows = config["interfaces"][group]
                .as_hash()
                .ok_or_else(|| format!("interfaces.{group} is not a mapping"))?;
            for (topic, row) in group_rows {
                let topic = topic.as_str().ok_or("a topic is not a string")?;
                rows.extend(interface(topic, direction, row, &interfaces, &contracts)?);
            }
        }
        Ok(Self {
            carrier_data_id,
            interfaces: rows,
        })
    }

    /// Every protected interface row, in file order. A section 8.2 row with
    /// no Data ID in `interfaces.contract.yaml` is not protected yet, and is
    /// not among them.
    #[must_use]
    pub fn interfaces(&self) -> &[E2eInterface] {
        &self.interfaces
    }

    /// The rows of one section.
    pub fn rows(&self, direction: Direction) -> impl Iterator<Item = &E2eInterface> {
        self.interfaces
            .iter()
            .filter(move |row| row.direction == direction)
    }

    /// The row of `topic`.
    #[must_use]
    pub fn interface(&self, topic: &str) -> Option<&E2eInterface> {
        self.interfaces.iter().find(|row| row.topic == topic)
    }

    /// Whether the carrier puts a Data ID on the wire.
    #[must_use]
    pub fn carrier_carries_data_id(&self) -> bool {
        self.carrier_data_id
    }

    /// The Data ID a frame of `interface` carries: its own when the carrier
    /// carries one, else `None`.
    #[must_use]
    pub fn carried_data_id(&self, interface: &E2eInterface) -> Option<u16> {
        self.carrier_data_id.then_some(interface.data_id)
    }
}

fn load(text: &str) -> Result<Yaml, String> {
    YamlLoader::load_from_str(text)
        .map_err(|error| error.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "an empty document".to_owned())
}

fn interface(
    topic: &str,
    direction: Direction,
    row: &Yaml,
    interfaces: &Yaml,
    contracts: &[Yaml],
) -> Result<Option<E2eInterface>, String> {
    let profile = match row["profile"].as_str() {
        Some("A") => E2eProfile::A,
        Some("B") => E2eProfile::B,
        _ => return Err(format!("{topic}: no profile A or B")),
    };
    let declared = &interfaces["topics"][topic];
    let data_id = if direction == Direction::ActuatorGateway {
        &row["data_id"]
    } else {
        &declared["e2e"]["data_id"]
    };
    if direction == Direction::IslandToHpc && data_id.as_i64().is_none() {
        return Ok(None);
    }
    let data_id = data_id
        .as_i64()
        .and_then(|id| u16::try_from(id).ok())
        .ok_or_else(|| format!("{topic}: no 16-bit data_id"))?;
    let edge = row["edge"]
        .as_str()
        .ok_or_else(|| format!("{topic}: no edge"))?
        .to_owned();
    let (period, age_limit) = if direction == Direction::HpcToIsland {
        let rate = declared["rate"]
            .as_str()
            .ok_or_else(|| format!("{topic}: no rate in interfaces.contract.yaml"))?;
        (Some(period_of(rate)?), age_limit(topic, contracts)?)
    } else {
        (None, None)
    };
    Ok(Some(E2eInterface {
        topic: topic.to_owned(),
        direction,
        edge,
        profile,
        data_id,
        period,
        age_limit,
    }))
}

/// The `max_latency` the subscribers of `topic` state; `None` when no node
/// subscribes it.
fn age_limit(topic: &str, contracts: &[Yaml]) -> Result<Option<Duration>, String> {
    let mut limit = None;
    for contract in contracts {
        let endpoints = contract["topics"][topic]["sub"]
            .as_vec()
            .into_iter()
            .flatten();
        for endpoint in endpoints.filter_map(Yaml::as_str) {
            let (node, name) = endpoint
                .split_once('/')
                .ok_or_else(|| format!("{topic}: endpoint {endpoint} names no node"))?;
            let text = contract["nodes"][node]["sub"][name]["max_latency"]
                .as_str()
                .ok_or_else(|| format!("{topic}: no max_latency on {endpoint}"))?;
            let this = duration(text)?;
            if limit.is_some_and(|other| other != this) {
                return Err(format!(
                    "{topic}: its subscribers state different age limits"
                ));
            }
            limit = Some(this);
        }
    }
    Ok(limit)
}

fn period_of(rate: &str) -> Result<Duration, String> {
    let hertz: u64 = rate
        .strip_suffix("Hz")
        .and_then(|hz| hz.parse().ok())
        .filter(|&hz| hz > 0)
        .ok_or_else(|| format!("rate {rate} is not a whole number of Hz"))?;
    Ok(Duration::from_nanos(1_000_000_000 / hertz))
}

fn duration(text: &str) -> Result<Duration, String> {
    let parse = |number: &str| number.parse::<u64>().ok();
    if let Some(ms) = text.strip_suffix("ms").and_then(parse) {
        Ok(Duration::from_millis(ms))
    } else if let Some(s) = text.strip_suffix('s').and_then(parse) {
        Ok(Duration::from_secs(s))
    } else {
        Err(format!("duration {text} is not whole ms or s"))
    }
}

/// Why a receiver rejects a frame: a row of the section 8.4 threat table
/// detected. `N1` raises each as an `E2E_VERIFY_FAIL` event to `N8`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The CRC does not match the frame: corruption or truncation.
    Corrupted,
    /// The frame carries another interface's Data ID: insertion,
    /// masquerade, or an addressing error.
    WrongDataId {
        /// The Data ID the frame carries.
        carried: u16,
    },
    /// The counter is not past the last one: a repeated or reordered frame.
    Repeated,
    /// The counter skipped `missing` frames: loss.
    Lost {
        /// How many frames are missing.
        missing: u32,
    },
    /// The frame is older than the row's age limit on arrival.
    Stale {
        /// Arrival time minus the frame's stamp.
        age: Duration,
    },
}

/// The receive-side verdict for one interface.
///
/// The rule is nano-ros's companion frame check (`CompanionVerifier`): a
/// frame whose CRC does not match, or that carries another Data ID, is
/// refused and leaves the counter where it was. Of the frames taken, the
/// first sets the expected counter; a counter below it is a duplicate, one
/// above it a gap, and the counter moves on from it. A frame passes only
/// with no gap, no duplicate and an age within the row's limit.
#[derive(Clone, Debug)]
pub struct E2eCheck {
    data_id: u16,
    age_limit: Option<Duration>,
    expected: Option<u32>,
}

impl E2eCheck {
    /// A receiver of `interface` that has seen no frame.
    #[must_use]
    pub fn new(interface: &E2eInterface) -> Self {
        Self {
            data_id: interface.data_id,
            age_limit: interface.age_limit,
            expected: None,
        }
    }

    /// The verdict on one delivered frame.
    ///
    /// # Errors
    ///
    /// The first threat detected, in the order corruption, Data ID,
    /// sequence, age.
    pub fn check<T>(&mut self, delivery: &Delivery<T>) -> Result<(), Rejection> {
        let frame = &delivery.frame;
        if !frame.intact {
            return Err(Rejection::Corrupted);
        }
        if let Some(carried) = frame.data_id.filter(|&carried| carried != self.data_id) {
            return Err(Rejection::WrongDataId { carried });
        }
        self.sequence(frame.counter)?;
        let age = Duration::from_nanos(delivery.at.checked_nanos_since(frame.stamp).unwrap_or(0));
        match self.age_limit {
            Some(limit) if age > limit => Err(Rejection::Stale { age }),
            _ => Ok(()),
        }
    }

    fn sequence(&mut self, counter: u32) -> Result<(), Rejection> {
        let Some(expected) = self.expected else {
            self.expected = Some(counter.wrapping_add(1));
            return Ok(());
        };
        if counter < expected {
            return Err(Rejection::Repeated);
        }
        self.expected = Some(counter.wrapping_add(1));
        match counter - expected {
            0 => Ok(()),
            missing => Err(Rejection::Lost { missing }),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use super::{Direction, E2eConfig, E2eProfile, duration, period_of};

    #[test]
    fn reads_the_bringup() {
        let config = E2eConfig::bringup();
        let heartbeat = config.interface("/si/in/heartbeat").unwrap();
        assert_eq!(heartbeat.profile, E2eProfile::B);
        assert_eq!(heartbeat.direction, Direction::HpcToIsland);
        assert_eq!(heartbeat.period, Some(Duration::from_millis(10)));
        assert_eq!(heartbeat.age_limit, Some(Duration::from_millis(20)));
        let state = config.interface("/si/out/state").unwrap();
        assert_eq!(state.profile, E2eProfile::A);
        assert_eq!(state.age_limit, None);
    }

    #[test]
    fn every_section_8_1_row_has_a_rate() {
        let config = E2eConfig::bringup();
        assert!(config.rows(Direction::HpcToIsland).count() > 0);
        for row in config.rows(Direction::HpcToIsland) {
            assert!(row.period.is_some(), "{row:?}");
        }
    }

    #[test]
    fn a_row_has_an_age_limit_once_a_node_subscribes_it() {
        let config = E2eConfig::bringup();
        let unconsumed: Vec<_> = config
            .rows(Direction::HpcToIsland)
            .filter(|row| row.age_limit.is_none())
            .map(|row| row.topic.as_str())
            .collect();
        assert_eq!(
            unconsumed,
            [
                "/planning/scenario_planning/trajectory",
                "/si/in/corridor",
                "/localization/acceleration",
                "/si/in/refuge",
                "/perception/object_recognition/objects",
            ]
        );
    }

    #[test]
    fn data_ids_are_unique() {
        let config = E2eConfig::bringup();
        let mut ids: Vec<_> = config.interfaces().iter().map(|row| row.data_id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), config.interfaces().len());
    }

    #[test]
    fn parses_rates_and_durations() {
        assert_eq!(period_of("50Hz"), Ok(Duration::from_millis(20)));
        assert!(period_of("2.5Hz").is_err());
        assert_eq!(duration("300ms"), Ok(Duration::from_millis(300)));
        assert_eq!(duration("2s"), Ok(Duration::from_secs(2)));
        assert!(duration("2 min").is_err());
    }
}
