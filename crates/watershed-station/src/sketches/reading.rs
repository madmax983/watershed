//! A reading as a logger sends it, and the rules a batch must keep.

use std::fmt;

use autumn_web::prelude::*;
use serde::{Deserialize, Serialize};

use super::{MAX_BATCH, MAX_NOTE_LEN, MAX_RECORD, MAX_STAGE_CM, MIN_STAGE_CM};

/// The longest reading id, in bytes.
pub const MAX_READING_ID_LEN: usize = 128;

/// The id of one reading. A logger gives it; a replay repeats it.
///
/// Rules: 1 to [`MAX_READING_ID_LEN`] bytes, with no control character.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ReadingId(String);

/// Why a reading id is not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReadingIdError {
    /// The length is not 1 to [`MAX_READING_ID_LEN`] bytes.
    #[error("a reading id has 1 to {MAX_READING_ID_LEN} bytes, not {0}")]
    Length(usize),
    /// The id has a control character.
    #[error("a reading id cannot contain a control character")]
    Control,
}

impl ReadingId {
    /// Make a reading id.
    ///
    /// # Errors
    ///
    /// Returns a [`ReadingIdError`] when the text breaks a rule.
    pub fn new(s: impl Into<String>) -> Result<Self, ReadingIdError> {
        let s = s.into();
        if s.is_empty() || s.len() > MAX_READING_ID_LEN {
            return Err(ReadingIdError::Length(s.len()));
        }
        if s.chars().any(char::is_control) {
            return Err(ReadingIdError::Control);
        }
        Ok(Self(s))
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ReadingId {
    type Error = ReadingIdError;

    fn try_from(s: String) -> Result<Self, ReadingIdError> {
        Self::new(s)
    }
}

impl From<ReadingId> for String {
    fn from(id: ReadingId) -> Self {
        id.0
    }
}

impl fmt::Display for ReadingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One reading of a station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct Reading {
    /// The reading's id.
    #[wire(type = "string")]
    pub id: ReadingId,
    /// Stage relative to the gauge datum, in centimetres. It can be negative.
    pub stage_cm: i32,
    /// Discharge, in litres per second.
    pub discharge_lps: u32,
    /// A field note, if the observer wrote one.
    #[serde(default)]
    pub note: Option<String>,
}

impl Reading {
    /// A reading with no note.
    #[must_use]
    pub const fn new(id: ReadingId, stage_cm: i32, discharge_lps: u32) -> Self {
        Self {
            id,
            stage_cm,
            discharge_lps,
            note: None,
        }
    }

    /// The same reading with a field note.
    #[must_use]
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Check the stage range and the note length.
    ///
    /// # Errors
    ///
    /// Returns the rule that the reading breaks.
    pub fn check(&self) -> Result<(), ReadingError> {
        if !(MIN_STAGE_CM..=MAX_STAGE_CM).contains(&self.stage_cm) {
            return Err(ReadingError::Stage {
                id: self.id.clone(),
                stage_cm: self.stage_cm,
            });
        }
        let len = self.note.as_ref().map_or(0, String::len);
        if len > MAX_NOTE_LEN {
            return Err(ReadingError::Note {
                id: self.id.clone(),
                len,
            });
        }
        Ok(())
    }
}

/// A batch of readings from one logger upload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct ReadingBatch {
    /// The readings, in the order the logger took them.
    pub readings: Vec<Reading>,
}

/// What the station did with a batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct BatchReceipt {
    /// Readings that are new and now in the record.
    pub accepted: u64,
    /// Readings that the Bloom filter flagged and the record confirmed as
    /// seen, in batch order. The station does not record them again.
    #[wire(opaque)]
    pub replayed: Vec<ReadingId>,
    /// Readings that the Bloom filter flagged but the record did not hold.
    /// The station recorded them.
    pub bloom_false_positives: u64,
}

/// Why the station refused a batch. A refused batch changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadingError {
    /// The stage is outside [`MIN_STAGE_CM`] to [`MAX_STAGE_CM`].
    #[error("reading {id}: stage {stage_cm} cm is outside {MIN_STAGE_CM} to {MAX_STAGE_CM} cm")]
    Stage {
        /// The reading.
        id: ReadingId,
        /// Its stage.
        stage_cm: i32,
    },
    /// The note is longer than [`MAX_NOTE_LEN`] bytes.
    #[error("reading {id}: the note has {len} bytes; the limit is {MAX_NOTE_LEN}")]
    Note {
        /// The reading.
        id: ReadingId,
        /// The note length, in bytes.
        len: usize,
    },
    /// The batch has more than [`MAX_BATCH`] readings.
    #[error("a batch has at most {MAX_BATCH} readings, not {len}")]
    BatchTooLarge {
        /// The batch length.
        len: usize,
    },
    /// The record cannot hold the new readings.
    #[error("the record holds {held} of {MAX_RECORD} readings; {adding} more do not fit")]
    RecordFull {
        /// Readings in the record.
        held: usize,
        /// New readings in the batch.
        adding: usize,
    },
}
