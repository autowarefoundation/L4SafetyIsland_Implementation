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

//! Island state machine, `v_hold` ramp, timers and fault bookkeeping
//! (design section 3.2, ARCHITECTURE.md section 3).
//!
//! WP0 adds the fault-code table, `N8` the DTC store and `N3` the island
//! mode machine.

#![no_std]

pub mod dtc;
pub mod fault_code;
pub mod island_mode;

pub use dtc::{
    DTC_CAPACITY, DTC_RECORD_LEN, Dtc, DtcDecodeError, DtcStore, DtcTable, Sensor, SensorSet,
};
pub use fault_code::{FaultCode, WP3_FAULT_CODES};
