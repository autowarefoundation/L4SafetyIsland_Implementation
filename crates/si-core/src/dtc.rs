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

//! The `N8` DTC store (design V1.0 section 6.1, `N8`; badge R of the
//! message-flow catalogue): one diagnostic trouble code per fault code, kept
//! across drive cycles.
//!
//! The store itself is a port, the [`DtcStore`] trait: the node computes
//! which entries changed, and its platform writes them to non-volatile
//! memory and reads them back at boot. Each entry has a fixed-size,
//! checksummed encoding, so a platform stores bytes and nothing else.

use crate::FaultCode;

/// The sensors of `SensorValidity.sensor` (and `SensorHealth.sensor`), in
/// their design V1.0 D8 rank: the camera is mandatory, the rest rank below
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Sensor {
    /// The forward camera, rank 1 and mandatory.
    Camera = 0,
    /// Radar, rank 2.
    Radar = 1,
    /// Ultrasonic, rank 3.
    Ultrasonic = 2,
    /// IMU and GNSS, rank 4.
    ImuGnss = 3,
    /// 2D (here 3D) lidar, optional.
    Lidar = 4,
}

impl Sensor {
    /// Every sensor, camera first.
    pub const ALL: [Self; 5] = [
        Self::Camera,
        Self::Radar,
        Self::Ultrasonic,
        Self::ImuGnss,
        Self::Lidar,
    ];

    /// The sensor with this `SensorValidity.sensor` number.
    #[must_use]
    pub const fn from_u8(id: u8) -> Option<Self> {
        match id {
            0 => Some(Self::Camera),
            1 => Some(Self::Radar),
            2 => Some(Self::Ultrasonic),
            3 => Some(Self::ImuGnss),
            4 => Some(Self::Lidar),
            _ => None,
        }
    }

    const fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// A set of [`Sensor`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SensorSet(u8);

impl SensorSet {
    /// No sensor.
    pub const EMPTY: Self = Self(0);

    /// The set with `sensor` added.
    #[must_use]
    pub const fn with(self, sensor: Sensor) -> Self {
        Self(self.0 | sensor.bit())
    }

    /// The set with `sensor` removed.
    #[must_use]
    pub const fn without(self, sensor: Sensor) -> Self {
        Self(self.0 & !sensor.bit())
    }

    /// True when `sensor` is in the set.
    #[must_use]
    pub const fn contains(self, sensor: Sensor) -> bool {
        self.0 & sensor.bit() != 0
    }

    /// The members, camera first.
    pub fn iter(self) -> impl Iterator<Item = Sensor> {
        Sensor::ALL.into_iter().filter(move |s| self.contains(*s))
    }

    const fn bits(self) -> u8 {
        self.0
    }

    const fn from_bits(bits: u8) -> Option<Self> {
        if bits >> Sensor::ALL.len() == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }
}

/// One diagnostic trouble code: a fault code, who raised it, how often, and
/// what the island still had when it was last raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dtc {
    /// The fault.
    pub code: FaultCode,
    /// `FaultEvent.source` of the last report (0 for the FSI line).
    pub source: u16,
    /// Drive cycles in which the fault was raised, saturating.
    pub occurrences: u16,
    /// Raised in the current drive cycle. Cleared when the store is read
    /// back at boot.
    pub active: bool,
    /// For `SENSING_BLACKOUT`: the lower-ranked sensors still valid when the
    /// blackout was declared. Empty for every other code.
    pub alive_sensors: SensorSet,
    /// Nanoseconds since boot at the last raise, in the drive cycle that
    /// raised it.
    pub last_raised_ns: u64,
}

/// The length of an encoded [`Dtc`].
pub const DTC_RECORD_LEN: usize = 22;

const RECORD_VERSION: u8 = 1;

/// Why an encoded [`Dtc`] was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DtcDecodeError {
    /// The checksum does not match: the record was torn or corrupted.
    Checksum,
    /// A record of another layout version.
    Version,
    /// A fault code or sensor the table does not know.
    Content,
}

impl Dtc {
    /// The encoding: version, code, source, occurrences, flags, sensors,
    /// time, a zero byte, then a Fletcher-16 checksum over the rest;
    /// little-endian.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; DTC_RECORD_LEN] {
        let mut out = [0; DTC_RECORD_LEN];
        out[0] = RECORD_VERSION;
        out[1..5].copy_from_slice(&self.code.as_u32().to_le_bytes());
        out[5..7].copy_from_slice(&self.source.to_le_bytes());
        out[7..9].copy_from_slice(&self.occurrences.to_le_bytes());
        out[9] = u8::from(self.active);
        out[10] = self.alive_sensors.bits();
        out[11..19].copy_from_slice(&self.last_raised_ns.to_le_bytes());
        let sum = fletcher16(&out[..20]);
        out[20..22].copy_from_slice(&sum.to_le_bytes());
        out
    }

    /// The entry `bytes` encodes.
    ///
    /// # Errors
    ///
    /// A record that is torn, of another version, or names an unknown code.
    pub fn from_bytes(bytes: &[u8; DTC_RECORD_LEN]) -> Result<Self, DtcDecodeError> {
        if fletcher16(&bytes[..20]).to_le_bytes() != [bytes[20], bytes[21]] {
            return Err(DtcDecodeError::Checksum);
        }
        if bytes[0] != RECORD_VERSION || bytes[19] != 0 {
            return Err(DtcDecodeError::Version);
        }
        let code =
            FaultCode::from_u32(u32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]))
                .filter(|code| *code != FaultCode::None)
                .ok_or(DtcDecodeError::Content)?;
        let alive_sensors = SensorSet::from_bits(bytes[10]).ok_or(DtcDecodeError::Content)?;
        let mut time = [0; 8];
        time.copy_from_slice(&bytes[11..19]);
        Ok(Self {
            code,
            source: u16::from_le_bytes([bytes[5], bytes[6]]),
            occurrences: u16::from_le_bytes([bytes[7], bytes[8]]),
            active: bytes[9] != 0,
            alive_sensors,
            last_raised_ns: u64::from_le_bytes(time),
        })
    }
}

/// Fletcher-16 over `data`.
fn fletcher16(data: &[u8]) -> u16 {
    let (mut a, mut b) = (0_u16, 0_u16);
    for byte in data {
        a = (a + u16::from(*byte)) % 255;
        b = (b + a) % 255;
    }
    (b << 8) | a
}

/// The number of entries a [`DtcTable`] holds: one per fault code, with room
/// for the codes of later work packages.
pub const DTC_CAPACITY: usize = 16;

/// The DTCs, one slot per fault code (the slot is the code's number).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DtcTable {
    entries: [Option<Dtc>; DTC_CAPACITY],
}

impl Default for DtcTable {
    fn default() -> Self {
        Self::new()
    }
}

impl DtcTable {
    /// An empty table.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: [None; DTC_CAPACITY],
        }
    }

    const fn slot(code: FaultCode) -> usize {
        code.as_u32() as usize
    }

    /// The entry of `code`.
    #[must_use]
    pub fn get(&self, code: FaultCode) -> Option<&Dtc> {
        self.entries.get(Self::slot(code)).and_then(Option::as_ref)
    }

    /// Store `dtc` in its code's slot, replacing what was there. A code
    /// beyond the capacity is not stored.
    pub fn put(&mut self, dtc: Dtc) {
        if let Some(slot) = self.entries.get_mut(Self::slot(dtc.code)) {
            *slot = Some(dtc);
        }
    }

    /// Every stored entry, in code order.
    pub fn iter(&self) -> impl Iterator<Item = &Dtc> {
        self.entries.iter().flatten()
    }

    /// The table as read back at boot: every entry kept, none active, since a
    /// new drive cycle has begun.
    #[must_use]
    pub fn for_new_cycle(mut self) -> Self {
        for dtc in self.entries.iter_mut().flatten() {
            dtc.active = false;
        }
        self
    }
}

/// The non-volatile memory behind the DTC table, implemented by each
/// platform. The node does no I/O: it reports changed entries, and the
/// platform calls [`DtcStore::save`] with each.
pub trait DtcStore {
    /// Why the memory could not be read or written.
    type Error;

    /// Every entry the memory holds. A torn or unknown record is skipped.
    ///
    /// # Errors
    ///
    /// The memory cannot be read.
    fn load(&mut self) -> Result<DtcTable, Self::Error>;

    /// Write `dtc` over the stored entry of its code.
    ///
    /// # Errors
    ///
    /// The memory cannot be written.
    fn save(&mut self, dtc: &Dtc) -> Result<(), Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::{
        DTC_RECORD_LEN, Dtc, DtcDecodeError, DtcTable, FaultCode, Sensor, SensorSet, fletcher16,
    };

    fn blackout() -> Dtc {
        Dtc {
            code: FaultCode::SensingBlackout,
            source: 17,
            occurrences: 3,
            active: true,
            alive_sensors: SensorSet::EMPTY.with(Sensor::Radar).with(Sensor::ImuGnss),
            last_raised_ns: 1_234_567_890_123,
        }
    }

    #[test]
    fn a_record_round_trips() {
        let dtc = blackout();
        assert_eq!(Dtc::from_bytes(&dtc.to_bytes()), Ok(dtc));
    }

    #[test]
    fn a_flipped_bit_is_refused() {
        let bytes = blackout().to_bytes();
        for index in 0..DTC_RECORD_LEN {
            let mut torn = bytes;
            torn[index] ^= 0x01;
            assert!(Dtc::from_bytes(&torn).is_err(), "byte {index}");
        }
    }

    #[test]
    fn an_unknown_code_or_version_is_refused() {
        let mut bytes = blackout().to_bytes();
        bytes[1] = 200;
        let sum = fletcher16(&bytes[..20]).to_le_bytes();
        bytes[20..22].copy_from_slice(&sum);
        assert_eq!(Dtc::from_bytes(&bytes), Err(DtcDecodeError::Content));
        let mut bytes = blackout().to_bytes();
        bytes[0] = 9;
        let sum = fletcher16(&bytes[..20]).to_le_bytes();
        bytes[20..22].copy_from_slice(&sum);
        assert_eq!(Dtc::from_bytes(&bytes), Err(DtcDecodeError::Version));
    }

    #[test]
    fn a_new_cycle_keeps_entries_and_clears_active() {
        let mut table = DtcTable::new();
        table.put(blackout());
        let next = table.for_new_cycle();
        let dtc = next.get(FaultCode::SensingBlackout).expect("kept");
        assert!(!dtc.active);
        assert_eq!(dtc.occurrences, 3);
        assert_eq!(next.iter().count(), 1);
    }

    #[test]
    fn sensor_sets_list_their_members_in_rank_order() {
        let set = SensorSet::EMPTY
            .with(Sensor::Lidar)
            .with(Sensor::Radar)
            .without(Sensor::Lidar)
            .with(Sensor::Ultrasonic);
        let members: [Option<Sensor>; 3] = {
            let mut it = set.iter();
            [it.next(), it.next(), it.next()]
        };
        assert_eq!(
            members,
            [Some(Sensor::Radar), Some(Sensor::Ultrasonic), None]
        );
    }
}
