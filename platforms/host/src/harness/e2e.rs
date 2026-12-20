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
//! [`E2eConfig::bringup`] reads the profile and Data ID of every interface
//! row from the bringup's `config/e2e.yaml`, and the rate and age limit of
//! every section 8.1 row from the `si_safety_gateway` (`N1`) contract.
//! Nothing here restates them.
//!
//! [`E2eCheck`] is the verdict a receiver reaches on one frame: nano-ros's
//! validated subscription (CRC, sequence and age against the contract
//! `max_latency`, as `nros_rmw::safety` states them), then the Data ID check `N1` adds
//! (WP0-WP3-SafetyFloor.md section 3, `N1`). It is the harness's model of
//! that verdict, run against the section 8.4 threat table; `N1` is tested
//! against the same table.

use core::time::Duration;
use std::sync::OnceLock;

use si_nodes::safety_gateway::Integrity;
use yaml_rust2::{Yaml, YamlLoader};

use super::Delivery;

const E2E_CONFIG: &str =
    include_str!("../../../../src/autoware_safety_island_bringup/config/e2e.yaml");
const GATEWAY_CONTRACT: &str = include_str!(
    "../../../../src/autoware_safety_island_bringup/launch/nodes/si_safety_gateway.contract.yaml"
);
const GATEWAY: &str = "si_safety_gateway";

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
    /// The publication period, from the topic's contract rate (section 8.1
    /// rows only).
    pub period: Option<Duration>,
    /// The age limit, from `N1`'s `max_latency` (section 8.1 rows only).
    pub age_limit: Option<Duration>,
    /// The name of `N1`'s subscription in its contract (section 8.1 rows
    /// only).
    pub gateway_endpoint: Option<String>,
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
    /// If `config/e2e.yaml` or the `si_safety_gateway` contract is
    /// malformed; `scripts/check_e2e.py` checks that they agree.
    pub fn bringup() -> &'static Self {
        static CONFIG: OnceLock<E2eConfig> = OnceLock::new();
        CONFIG.get_or_init(|| {
            Self::parse(E2E_CONFIG, GATEWAY_CONTRACT)
                .unwrap_or_else(|error| panic!("the bringup's E2E configuration: {error}"))
        })
    }

    /// Parse `config` (an `e2e.yaml`) with the rates and age limits of
    /// `gateway_contract` (a `si_safety_gateway` contract).
    ///
    /// # Errors
    ///
    /// A description of the first malformed or missing entry.
    pub fn parse(config: &str, gateway_contract: &str) -> Result<Self, String> {
        let config = load(config)?;
        let contract = load(gateway_contract)?;
        let carrier_data_id = config["carrier"]["data_id"]
            .as_bool()
            .ok_or("carrier.data_id is not a boolean")?;
        let mut interfaces = Vec::new();
        for (group, direction) in [
            ("hpc_to_island", Direction::HpcToIsland),
            ("island_to_hpc", Direction::IslandToHpc),
            ("actuator_gateway", Direction::ActuatorGateway),
        ] {
            let rows = config["interfaces"][group]
                .as_hash()
                .ok_or_else(|| format!("interfaces.{group} is not a mapping"))?;
            for (topic, row) in rows {
                let topic = topic.as_str().ok_or("a topic is not a string")?;
                interfaces.push(interface(topic, direction, row, &contract)?);
            }
        }
        Ok(Self {
            carrier_data_id,
            interfaces,
        })
    }

    /// Every interface row, in file order.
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

    /// Whether the carrier (nano-ros's E2E protocol) puts a Data ID on the
    /// wire.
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
    contract: &Yaml,
) -> Result<E2eInterface, String> {
    let profile = match row["profile"].as_str() {
        Some("A") => E2eProfile::A,
        Some("B") => E2eProfile::B,
        _ => return Err(format!("{topic}: no profile A or B")),
    };
    let data_id = row["data_id"]
        .as_i64()
        .and_then(|id| u16::try_from(id).ok())
        .ok_or_else(|| format!("{topic}: no 16-bit data_id"))?;
    let edge = row["edge"]
        .as_str()
        .ok_or_else(|| format!("{topic}: no edge"))?
        .to_owned();
    let (period, age_limit, gateway_endpoint) = if direction == Direction::HpcToIsland {
        let (endpoint, period, age_limit) = gateway_input(topic, contract)?;
        (Some(period), Some(age_limit), Some(endpoint))
    } else {
        (None, None, None)
    };
    Ok(E2eInterface {
        topic: topic.to_owned(),
        direction,
        edge,
        profile,
        data_id,
        period,
        age_limit,
        gateway_endpoint,
    })
}

/// The subscription, period and age limit of a section 8.1 topic in the `N1`
/// contract.
fn gateway_input(topic: &str, contract: &Yaml) -> Result<(String, Duration, Duration), String> {
    let row = &contract["topics"][topic];
    let rate = row["rate"]
        .as_str()
        .ok_or_else(|| format!("{topic}: no rate in the {GATEWAY} contract"))?;
    let endpoint = row["sub"]
        .as_vec()
        .into_iter()
        .flatten()
        .filter_map(Yaml::as_str)
        .find_map(|endpoint| endpoint.strip_prefix("si_safety_gateway/"))
        .ok_or_else(|| format!("{topic}: {GATEWAY} does not subscribe it"))?;
    let max_latency = contract["nodes"][GATEWAY]["sub"][endpoint]["max_latency"]
        .as_str()
        .ok_or_else(|| format!("{topic}: no max_latency on {GATEWAY}/{endpoint}"))?;
    Ok((
        endpoint.to_owned(),
        period_of(rate)?,
        duration(max_latency)?,
    ))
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
    /// The CRC does not match the payload: corruption or truncation.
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
/// The sequence rule is nano-ros's `SafetyValidator` (RFC-0028 section 6): the
/// first frame sets the expected counter; a counter below it is a
/// duplicate, one above it a gap; both move on from the frame's counter,
/// whatever its CRC. A frame passes only with a matching CRC, no gap, no
/// duplicate and an age within the row's limit (`IntegrityStatus::is_valid`).
/// `N1` then checks the Data ID, when the carrier delivers one.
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
        let sequence = self.sequence(frame.counter);
        if !frame.intact {
            return Err(Rejection::Corrupted);
        }
        if let Some(carried) = frame.data_id.filter(|&carried| carried != self.data_id) {
            return Err(Rejection::WrongDataId { carried });
        }
        sequence?;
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

/// nano-ros's validated subscription on one section 8.1 interface: the
/// sequence rule of `SafetyValidator` (RFC-0028 section 6), the CRC result,
/// and the age in whole milliseconds judged against the row's `max_latency`
/// (`IntegrityStatus::judged_against`: late when over it). The verdict is
/// the one `N1` reads (`si_nodes::safety_gateway::Integrity`); the Data ID
/// is not part of it, since the carrier has none (gap G1).
#[derive(Clone, Debug)]
pub struct ValidatedSubscription {
    max_latency_ms: Option<u32>,
    expected: Option<u32>,
}

impl ValidatedSubscription {
    /// A subscription of `interface` that has seen no frame.
    #[must_use]
    pub fn new(interface: &E2eInterface) -> Self {
        Self {
            max_latency_ms: interface
                .age_limit
                .map(|limit| u32::try_from(limit.as_millis()).unwrap_or(u32::MAX)),
            expected: None,
        }
    }

    /// nano-ros's verdict on one delivered frame.
    pub fn receive<T>(&mut self, delivery: &Delivery<T>) -> Integrity {
        let frame = &delivery.frame;
        let (gap, duplicate) = match self.expected {
            None => {
                self.expected = Some(frame.counter.wrapping_add(1));
                (0, false)
            }
            Some(expected) if frame.counter < expected => (0, true),
            Some(expected) => {
                self.expected = Some(frame.counter.wrapping_add(1));
                (i64::from(frame.counter - expected), false)
            }
        };
        let age_ms = delivery
            .at
            .checked_nanos_since(frame.stamp)
            .map_or(0, |nanos| nanos / 1_000_000);
        let age_ms = u32::try_from(age_ms).unwrap_or(u32::MAX);
        Integrity {
            gap,
            duplicate,
            crc_valid: Some(frame.intact),
            publisher_changed: false,
            age_ms: Some(age_ms),
            late: self.max_latency_ms.is_some_and(|max| age_ms > max),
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
    fn every_section_8_1_row_has_a_rate_and_an_age_limit() {
        let config = E2eConfig::bringup();
        assert!(config.rows(Direction::HpcToIsland).count() > 0);
        for row in config.rows(Direction::HpcToIsland) {
            assert!(row.period.is_some() && row.age_limit.is_some(), "{row:?}");
        }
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
