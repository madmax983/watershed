//! Act 5: what the river carried. Seven sketches over the station's own
//! readings.
//!
//! | sketch | key | question |
//! |---|---|---|
//! | `BloomFilter` | reading id | was this reading seen? (replays) |
//! | `HyperLogLog` | discharge | how many distinct discharges? |
//! | `CountMinSketch` | stage | how often was the river at this stage? |
//! | `MinHash` | field note shingles | are two notes near duplicates? |
//! | `DdSketch` | stage + offset | the stage quantiles |
//! | `SpaceSaving` | discharge | which discharges are most of the record? |
//! | `Reservoir` | reading id | a fair sample of the record |
//!
//! Readings come from logger batches (`POST /sketches/readings`) and from
//! each committed level ([`record_level`]). `GET /sketches` serves them.

mod book;
pub mod exact;
mod reading;
mod snapshot;

use std::sync::Arc;

use autumn_web::prelude::*;

pub use book::SketchBook;
pub use reading::{
    BatchReceipt, MAX_READING_ID_LEN, Reading, ReadingBatch, ReadingError, ReadingId,
    ReadingIdError,
};
pub use snapshot::{
    HitterRow, HitterTable, Mergeable, NoteSketch, QuantileRow, SampleView, SketchError,
    SketchSnapshot, note_sketch,
};

use crate::api::Level;
use crate::core::StationCore;

/// `DdSketch` drops negative values, so each stage is offset by this much
/// before it is observed. The relative accuracy applies to the offset value.
pub const STAGE_OFFSET_CM: i32 = 1_000;
/// The lowest stage a reading can have: the offset makes it zero.
pub const MIN_STAGE_CM: i32 = -STAGE_OFFSET_CM;
/// The highest stage a reading can have.
pub const MAX_STAGE_CM: i32 = 9_000;
/// The most readings in one batch.
pub const MAX_BATCH: usize = 5_000;
/// The most readings in a station's record.
pub const MAX_RECORD: usize = 20_000;
/// The most field notes a station serves one by one. The union keeps all.
pub const MAX_NOTES: usize = 256;
/// The longest field note, in bytes.
pub const MAX_NOTE_LEN: usize = 1_024;

/// The Bloom filter is sized for a full record.
pub const BLOOM_ITEMS: usize = MAX_RECORD;
/// The Bloom filter's false-positive rate at [`BLOOM_ITEMS`].
pub const BLOOM_FPR: f64 = 0.01;
/// `HyperLogLog` precision: 4096 registers, 1.6 % standard error.
pub const HLL_PRECISION: u8 = 12;
/// Count-Min: the overcount is at most this share of the stream...
pub const CMS_EPSILON: f64 = 0.01;
/// ...with probability `1 - CMS_DELTA`.
pub const CMS_DELTA: f64 = 0.01;
/// `DdSketch` relative accuracy.
pub const DD_ACCURACY: f64 = 0.01;
/// Space-Saving counters.
pub const HITTER_CAPACITY: usize = 16;
/// Reservoir sample size.
pub const SAMPLE_CAPACITY: usize = 32;
/// `MinHash` slots per note.
pub const NOTE_SLOTS: usize = 128;
/// Words per shingle in a field note.
pub const NOTE_WIDTH: usize = 3;
/// The stage quantiles that the station and the confluence report.
pub const QUANTILES: [f64; 3] = [0.5, 0.9, 0.99];

/// A stage on the offset scale that the stage sketch observes.
#[must_use]
pub fn stage_value(stage_cm: i32) -> f64 {
    f64::from(stage_cm) + f64::from(STAGE_OFFSET_CM)
}

/// A count as `u64`. A `usize` count fits on every supported target.
pub(crate) fn to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// A count as `f64`. Counts here stay far below 2^53.
#[allow(
    clippy::cast_precision_loss,
    reason = "counts here stay far below 2^53"
)]
pub(crate) const fn to_f64(n: u64) -> f64 {
    n as f64
}

fn book(state: &AppState) -> Arc<SketchBook> {
    state.extension_or_insert_with(SketchBook::new)
}

fn station(state: &AppState) -> AutumnResult<basin::ids::StationSlug> {
    state
        .extension::<StationCore>()
        .and_then(|core| core.role().slug().cloned())
        .ok_or_else(|| AutumnError::not_found_msg("this process is not a gauging station"))
}

fn refused(err: &ReadingError) -> AutumnError {
    match err {
        ReadingError::RecordFull { .. } => AutumnError::conflict_msg(err.to_string()),
        ReadingError::Stage { .. }
        | ReadingError::Note { .. }
        | ReadingError::BatchTooLarge { .. } => AutumnError::bad_request_msg(err.to_string()),
    }
}

/// Record a committed level in the station's sketches.
///
/// A standby or a stranger has no level, so this does nothing there.
pub fn record_level(state: &AppState, level: &Level) {
    if station(state).is_ok()
        && book(state)
            .record_live(&level.station, level.stage_cm, level.discharge_lps)
            .is_none()
    {
        tracing::warn!(station = %level.station, "station: a level did not go into the sketches");
    }
}

/// The station's sketches and its record.
///
/// # Errors
///
/// 404 if this process is not a station.
#[endpoint(service = "station")]
#[get("/sketches")]
#[public]
pub async fn sketches(State(state): State<AppState>) -> AutumnResult<Json<SketchSnapshot>> {
    let slug = station(&state)?;
    Ok(Json(book(&state).snapshot(slug)))
}

/// Record a logger batch. The Bloom filter flags a replay.
///
/// # Errors
///
/// 404 if this process is not a station; 400 for a reading that breaks a
/// rule; 409 when the record is full.
#[endpoint(service = "station")]
#[post("/sketches/readings")]
#[public]
pub async fn record_readings(
    State(state): State<AppState>,
    Json(batch): Json<ReadingBatch>,
) -> AutumnResult<Json<BatchReceipt>> {
    station(&state)?;
    book(&state)
        .record(&batch.readings)
        .map(Json)
        .map_err(|err| refused(&err))
}
