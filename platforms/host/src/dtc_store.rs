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

//! A file-backed [`DtcStore`]: the host's stand-in for the non-volatile
//! memory the board keeps DTCs in.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use si_core::{DTC_RECORD_LEN, Dtc, DtcStore, DtcTable};

/// DTC records in one file, one fixed-size record per fault code. A write
/// goes to a temporary file that then replaces the old one, so a crash
/// leaves either the old or the new table.
#[derive(Clone, Debug)]
pub struct FileDtcStore {
    path: PathBuf,
}

impl FileDtcStore {
    /// The store in `path`; the file is created on the first save.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn records(&self) -> io::Result<Vec<[u8; DTC_RECORD_LEN]>> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
        };
        Ok(bytes
            .chunks_exact(DTC_RECORD_LEN)
            .filter_map(|chunk| chunk.try_into().ok())
            .collect())
    }
}

impl DtcStore for FileDtcStore {
    type Error = io::Error;

    fn load(&mut self) -> io::Result<DtcTable> {
        let mut table = DtcTable::new();
        for record in self.records()? {
            if let Ok(dtc) = Dtc::from_bytes(&record) {
                table.put(dtc);
            }
        }
        Ok(table)
    }

    fn save(&mut self, dtc: &Dtc) -> io::Result<()> {
        let mut records: Vec<_> = self
            .records()?
            .into_iter()
            .filter(|record| Dtc::from_bytes(record).is_ok_and(|stored| stored.code != dtc.code))
            .collect();
        records.push(dtc.to_bytes());
        let temporary = self.path.with_extension("tmp");
        fs::write(&temporary, records.concat())?;
        fs::rename(&temporary, &self.path)
    }
}
