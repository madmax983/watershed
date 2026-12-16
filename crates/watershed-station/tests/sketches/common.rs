//! Helpers: readings, generated streams and books.

#![allow(dead_code, reason = "each test module uses a part")]

use basin::ids::StationSlug;
use proptest::prelude::*;
use watershed_station::sketches::{
    MAX_STAGE_CM, MIN_STAGE_CM, Reading, ReadingId, SketchBook, SketchSnapshot,
};

/// A reading id from text.
pub fn id(s: &str) -> ReadingId {
    ReadingId::new(s).expect("valid reading id")
}

/// A station slug from text.
pub fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("valid slug")
}

/// A reading with no note.
pub fn reading(name: &str, stage_cm: i32, discharge_lps: u32) -> Reading {
    Reading::new(id(name), stage_cm, discharge_lps)
}

/// `n` readings named `<prefix>-<i>` with a spread of stages and discharges.
pub fn readings(prefix: &str, n: u32) -> Vec<Reading> {
    (0..n)
        .map(|i| {
            let stage = i32::try_from(i % 400).expect("small") - 50;
            reading(&format!("{prefix}-{i}"), stage, (i * 7) % 300)
        })
        .collect()
}

/// A book that holds `readings`, with a fixed sample seed.
pub fn book_of(readings: &[Reading]) -> SketchBook {
    let book = SketchBook::with_sample_seed(7);
    book.record(readings).expect("a valid batch");
    book
}

/// The snapshot of a book that holds `readings`.
pub fn snapshot_of(station: &str, readings: &[Reading]) -> SketchSnapshot {
    book_of(readings).snapshot(slug(station))
}

/// One generated reading: stage and discharge, with a skew so some values
/// repeat often.
pub fn reading_values() -> impl Strategy<Value = (i32, u32)> {
    (
        prop_oneof![
            3 => MIN_STAGE_CM..=MAX_STAGE_CM,
            2 => 100i32..110,
            1 => Just(MIN_STAGE_CM),
        ],
        prop_oneof![3 => 0u32..5_000, 2 => 40u32..45],
    )
}

/// A generated stream of 0 to `max` readings with unique ids.
pub fn stream(max: usize) -> impl Strategy<Value = Vec<Reading>> {
    prop::collection::vec(reading_values(), 0..=max).prop_map(|values| {
        values
            .into_iter()
            .enumerate()
            .map(|(i, (stage, discharge))| reading(&format!("r-{i}"), stage, discharge))
            .collect()
    })
}
