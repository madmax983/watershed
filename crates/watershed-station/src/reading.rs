//! A reading and its id, and the one-line form of the hydro journal.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The longest reading id.
pub const MAX_ID_LEN: usize = 64;

/// Why a reading id or a journal line is not valid.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReadingError {
    /// The id is empty, too long, or has a character outside `[a-z0-9-]`.
    #[error("a reading id is 1 to {MAX_ID_LEN} characters of a-z, 0-9 and '-', not {0:?}")]
    Id(String),
    /// A journal line does not have four fields.
    #[error("a journal line has four fields, not {0:?}")]
    Fields(String),
    /// A journal field is not a number.
    #[error("journal field {field} is not a number: {value:?}")]
    Number {
        /// The field name.
        field: &'static str,
        /// The text found.
        value: String,
    },
}

/// The id of one reading. It is unique across processes and restores.
///
/// The station makes it from its boot id and a counter. A takeover gives a
/// new boot id, so an id of a lost reading is never used again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ReadingId(String);

impl ReadingId {
    /// Check and wrap an id.
    ///
    /// # Errors
    ///
    /// [`ReadingError::Id`] for an empty or long id, or a bad character.
    pub fn new(id: impl Into<String>) -> Result<Self, ReadingError> {
        let id = id.into();
        let valid = !id.is_empty()
            && id.len() <= MAX_ID_LEN
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if valid {
            Ok(Self(id))
        } else {
            Err(ReadingError::Id(id))
        }
    }

    /// The id of reading `n` of the process with boot id `boot`.
    ///
    /// # Errors
    ///
    /// [`ReadingError::Id`] when `boot` is not a valid id part.
    pub fn of(boot: &str, n: u64) -> Result<Self, ReadingError> {
        Self::new(format!("{boot}-{n}"))
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ReadingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for ReadingId {
    type Error = ReadingError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ReadingId> for String {
    fn from(id: ReadingId) -> Self {
        id.0
    }
}

/// One point of the time series in the hydro fleet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    /// The reading.
    pub id: ReadingId,
    /// Stage, in centimetres.
    pub stage_cm: u32,
    /// Discharge, in litres per second.
    pub discharge_lps: u32,
    /// When the station took the reading, in Unix milliseconds.
    pub at_ms: u64,
}

fn number<T: std::str::FromStr>(field: &'static str, value: &str) -> Result<T, ReadingError> {
    value.parse().map_err(|_| ReadingError::Number {
        field,
        value: value.to_owned(),
    })
}

impl Sample {
    /// The journal line, with no newline: four fields split by tabs.
    #[must_use]
    pub fn to_line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}",
            self.id, self.stage_cm, self.discharge_lps, self.at_ms
        )
    }

    /// Read one journal line.
    ///
    /// # Errors
    ///
    /// A [`ReadingError`] for a line that [`to_line`](Self::to_line) did
    /// not write.
    pub fn parse_line(line: &str) -> Result<Self, ReadingError> {
        let fields: Vec<&str> = line.split('\t').collect();
        let [id, stage, discharge, at] = fields.as_slice() else {
            return Err(ReadingError::Fields(line.to_owned()));
        };
        Ok(Self {
            id: ReadingId::new(*id)?,
            stage_cm: number("stage_cm", stage)?,
            discharge_lps: number("discharge_lps", discharge)?,
            at_ms: number("at_ms", at)?,
        })
    }
}
