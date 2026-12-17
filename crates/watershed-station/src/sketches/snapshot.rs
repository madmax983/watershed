//! What a station serves, and the sketches that merge across stations.
//!
//! Only Bloom, `HyperLogLog`, Count-Min and `MinHash` have `to_bytes`. A
//! `DdSketch`, a Space-Saving table and a reservoir have no bytes and no
//! serde, so the station serves what rebuilds them: the raw readings, the
//! hitter rows and the sample items.

use autumn_sketch::bloom::BloomFilter;
use autumn_sketch::distinct::HyperLogLog;
use autumn_sketch::frequency::CountMinSketch;
use autumn_sketch::minhash::MinHash;
use autumn_sketch::quantiles::DdSketch;
use autumn_web::prelude::*;
use basin::ids::StationSlug;
use serde::{Deserialize, Serialize};

use super::reading::{Reading, ReadingId};
use super::{
    BLOOM_FPR, BLOOM_ITEMS, CMS_DELTA, CMS_EPSILON, DD_ACCURACY, HLL_PRECISION, NOTE_SLOTS,
    NOTE_WIDTH, stage_value,
};

/// One station's sketches, as it serves them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, WireShape)]
pub struct SketchSnapshot {
    /// The station.
    #[wire(type = "string")]
    pub station: StationSlug,
    /// The record: every accepted reading, in order. The exact answers and
    /// the stage sketch come from it.
    pub readings: Vec<Reading>,
    /// Replayed readings that the station flagged and did not record.
    pub replays: u64,
    /// Readings that the Bloom filter flagged but the record did not hold.
    pub bloom_false_positives: u64,
    /// The Bloom filter of reading ids, as hex bytes.
    pub bloom: String,
    /// The `HyperLogLog` of discharges, as hex bytes.
    pub distinct: String,
    /// The Count-Min sketch of stages, as hex bytes.
    pub frequency: String,
    /// The `MinHash` of every field note's shingles, as hex bytes.
    pub notes_union: String,
    /// The latest field notes, each with its own `MinHash`.
    pub notes: Vec<NoteSketch>,
    /// The Space-Saving table of discharges.
    pub hitters: HitterTable,
    /// The reservoir sample of reading ids.
    pub sample: SampleView,
    /// The station's own stage quantiles, on the offset scale.
    pub stage: Vec<QuantileRow>,
}

/// One field note and its `MinHash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct NoteSketch {
    /// The reading that carries the note.
    #[wire(type = "string")]
    pub id: ReadingId,
    /// The note text.
    pub text: String,
    /// The note's `MinHash`, as hex bytes.
    pub minhash: String,
}

/// A Space-Saving table, row by row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct HitterTable {
    /// The number of counters.
    pub capacity: u64,
    /// The number of readings counted.
    pub total: u64,
    /// Every row, highest count first.
    pub rows: Vec<HitterRow>,
}

/// One row of a Space-Saving table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct HitterRow {
    /// The discharge, in litres per second.
    pub discharge_lps: u32,
    /// The upper bound of its count.
    pub count: u64,
    /// The most the count can be over. `count - error` is the lower bound.
    pub error: u64,
}

/// A reservoir sample.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct SampleView {
    /// The most items the sample holds.
    pub capacity: u64,
    /// The number of items offered.
    pub seen: u64,
    /// The sample.
    #[wire(opaque)]
    pub items: Vec<ReadingId>,
}

/// One quantile of the stage sketch.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, WireShape)]
pub struct QuantileRow {
    /// The quantile, from 0 to 1.
    pub q: f64,
    /// The value, on the offset scale. `None` for an empty sketch.
    pub value: Option<f64>,
}

/// Why sketches do not decode or merge.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SketchError {
    /// The bytes of a sketch do not decode.
    #[error("the {sketch} bytes do not decode")]
    Decode {
        /// The sketch.
        sketch: &'static str,
    },
    /// Two sketches have different shapes.
    #[error("the {sketch} sketches have different shapes")]
    Shape {
        /// The sketch.
        sketch: &'static str,
    },
}

/// The five sketches that merge exactly: a merge of two equals the sketch
/// of both streams.
#[derive(Debug, Clone, PartialEq)]
pub struct Mergeable {
    /// Reading ids seen.
    pub bloom: BloomFilter,
    /// Distinct discharges.
    pub distinct: HyperLogLog,
    /// How often each stage occurs.
    pub frequency: CountMinSketch,
    /// The union of every field note's shingles.
    pub notes: MinHash,
    /// Stage quantiles, on the offset scale.
    pub stage: DdSketch,
}

impl Default for Mergeable {
    fn default() -> Self {
        Self::empty()
    }
}

/// The `MinHash` of one field note.
#[must_use]
pub fn note_sketch(text: &str) -> MinHash {
    MinHash::of_text(text, NOTE_WIDTH, NOTE_SLOTS)
}

fn decode(hex_text: &str, sketch: &'static str) -> Result<Vec<u8>, SketchError> {
    hex::decode(hex_text).map_err(|_| SketchError::Decode { sketch })
}

impl Mergeable {
    /// Empty sketches of the Watershed shape.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            bloom: BloomFilter::new(BLOOM_ITEMS, BLOOM_FPR),
            distinct: HyperLogLog::new(HLL_PRECISION),
            frequency: CountMinSketch::new(CMS_EPSILON, CMS_DELTA),
            notes: MinHash::new(NOTE_SLOTS),
            stage: DdSketch::new(DD_ACCURACY),
        }
    }

    /// Add one reading. Returns the `MinHash` of its note, if it has one.
    pub fn observe(&mut self, reading: &Reading) -> Option<MinHash> {
        self.bloom.insert(reading.id.as_str());
        self.distinct.insert(&reading.discharge_lps);
        self.frequency.increment(&reading.stage_cm);
        self.stage.observe(stage_value(reading.stage_cm));
        let note = reading.note.as_deref().map(note_sketch)?;
        // Both have `NOTE_SLOTS` slots, so the merge cannot fail.
        let _ = self.notes.merge(&note);
        Some(note)
    }

    /// The sketches of a stream.
    #[must_use]
    pub fn of_readings<'a>(readings: impl IntoIterator<Item = &'a Reading>) -> Self {
        let mut out = Self::empty();
        for reading in readings {
            out.observe(reading);
        }
        out
    }

    /// Decode a station's sketches. The stage sketch is rebuilt from the
    /// record, because a `DdSketch` has no bytes.
    ///
    /// # Errors
    ///
    /// [`SketchError::Decode`] when a sketch does not decode.
    pub fn from_snapshot(snap: &SketchSnapshot) -> Result<Self, SketchError> {
        let bloom = BloomFilter::from_bytes(&decode(&snap.bloom, "bloom")?)
            .ok_or(SketchError::Decode { sketch: "bloom" })?;
        let distinct = HyperLogLog::from_bytes(&decode(&snap.distinct, "distinct")?)
            .ok_or(SketchError::Decode { sketch: "distinct" })?;
        let frequency = CountMinSketch::from_bytes(&decode(&snap.frequency, "frequency")?).ok_or(
            SketchError::Decode {
                sketch: "frequency",
            },
        )?;
        let notes = MinHash::from_bytes(&decode(&snap.notes_union, "notes")?)
            .ok_or(SketchError::Decode { sketch: "notes" })?;
        let mut stage = DdSketch::new(DD_ACCURACY);
        for reading in &snap.readings {
            stage.observe(stage_value(reading.stage_cm));
        }
        Ok(Self {
            bloom,
            distinct,
            frequency,
            notes,
            stage,
        })
    }

    /// Add `other` in. A refused merge changes nothing.
    ///
    /// # Errors
    ///
    /// [`SketchError::Shape`] when a sketch has another shape.
    pub fn merge(&mut self, other: &Self) -> Result<(), SketchError> {
        let mut next = self.clone();
        next.bloom
            .merge(&other.bloom)
            .map_err(|_| SketchError::Shape { sketch: "bloom" })?;
        next.distinct
            .merge(&other.distinct)
            .map_err(|_| SketchError::Shape { sketch: "distinct" })?;
        next.frequency
            .merge(&other.frequency)
            .map_err(|_| SketchError::Shape {
                sketch: "frequency",
            })?;
        next.notes
            .merge(&other.notes)
            .map_err(|_| SketchError::Shape { sketch: "notes" })?;
        next.stage
            .merge(&other.stage)
            .map_err(|_| SketchError::Shape { sketch: "stage" })?;
        *self = next;
        Ok(())
    }

    /// The sketches with bytes, as hex: bloom, distinct, frequency, notes.
    #[must_use]
    pub fn to_hex(&self) -> [String; 4] {
        [
            hex::encode(self.bloom.to_bytes()),
            hex::encode(self.distinct.to_bytes()),
            hex::encode(self.frequency.to_bytes()),
            hex::encode(self.notes.to_bytes()),
        ]
    }
}
