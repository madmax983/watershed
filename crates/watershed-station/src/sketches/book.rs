//! The station's book: the record of readings and the seven sketches.

use std::collections::{HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

use autumn_sketch::heavy_hitters::SpaceSaving;
use autumn_sketch::reservoir::Reservoir;
use basin::ids::StationSlug;

use super::reading::{BatchReceipt, Reading, ReadingError, ReadingId};
use super::snapshot::{
    HitterRow, HitterTable, Mergeable, NoteSketch, QuantileRow, SampleView, SketchSnapshot,
};
use super::{HITTER_CAPACITY, MAX_BATCH, MAX_NOTES, MAX_RECORD, MAX_STAGE_CM, QUANTILES};
use super::{SAMPLE_CAPACITY, to_u64};

#[derive(Debug)]
struct Inner {
    sketches: Mergeable,
    hitters: SpaceSaving<u32>,
    sample: Reservoir<ReadingId>,
    notes: VecDeque<NoteSketch>,
    record: Vec<Reading>,
    ids: HashSet<ReadingId>,
    replays: u64,
    bloom_false_positives: u64,
    live: u64,
}

/// One station's readings and its seven sketches.
///
/// The record is exact. The Bloom filter answers "seen?" first. Only a
/// "probably seen" answer goes to the record.
#[derive(Debug)]
pub struct SketchBook {
    inner: Mutex<Inner>,
}

impl Default for SketchBook {
    fn default() -> Self {
        Self::new()
    }
}

/// How one reading of a batch is sorted before the book changes.
enum Verdict {
    New { bloom_false_positive: bool },
    Replay,
}

impl SketchBook {
    /// An empty book. The sample seeds itself at random.
    #[must_use]
    pub fn new() -> Self {
        Self::with_sample(Reservoir::new(SAMPLE_CAPACITY))
    }

    /// An empty book whose sample replays from `seed`, for tests.
    #[must_use]
    pub fn with_sample_seed(seed: u64) -> Self {
        Self::with_sample(Reservoir::with_seed(SAMPLE_CAPACITY, seed))
    }

    fn with_sample(sample: Reservoir<ReadingId>) -> Self {
        Self {
            inner: Mutex::new(Inner {
                sketches: Mergeable::empty(),
                hitters: SpaceSaving::new(HITTER_CAPACITY),
                sample,
                notes: VecDeque::new(),
                record: Vec::new(),
                ids: HashSet::new(),
                replays: 0,
                bloom_false_positives: 0,
                live: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // The sketch calls do not panic, so a poisoned lock holds a
        // complete update.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The number of readings in the record.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().record.len()
    }

    /// Whether the record is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Record a batch. A replayed reading is flagged and not recorded again.
    ///
    /// # Errors
    ///
    /// A [`ReadingError`] when a reading breaks a rule, the batch is too
    /// large, or the record cannot hold the new readings. A refused batch
    /// changes nothing.
    pub fn record(&self, batch: &[Reading]) -> Result<BatchReceipt, ReadingError> {
        if batch.len() > MAX_BATCH {
            return Err(ReadingError::BatchTooLarge { len: batch.len() });
        }
        for reading in batch {
            reading.check()?;
        }
        let mut inner = self.lock();
        let verdicts = inner.sort(batch);
        let adding = verdicts
            .iter()
            .filter(|v| matches!(v, Verdict::New { .. }))
            .count();
        if inner.record.len().saturating_add(adding) > MAX_RECORD {
            return Err(ReadingError::RecordFull {
                held: inner.record.len(),
                adding,
            });
        }
        let mut receipt = BatchReceipt {
            accepted: 0,
            replayed: Vec::new(),
            bloom_false_positives: 0,
        };
        for (reading, verdict) in batch.iter().zip(verdicts) {
            match verdict {
                Verdict::Replay => receipt.replayed.push(reading.id.clone()),
                Verdict::New {
                    bloom_false_positive,
                } => {
                    inner.add(reading);
                    receipt.accepted += 1;
                    receipt.bloom_false_positives += u64::from(bloom_false_positive);
                }
            }
        }
        inner.replays += to_u64(receipt.replayed.len());
        inner.bloom_false_positives += receipt.bloom_false_positives;
        drop(inner);
        Ok(receipt)
    }

    /// Record a committed level as a reading with a new id.
    ///
    /// Returns the id, or `None` if the stage is past [`MAX_STAGE_CM`] or
    /// the record is full.
    pub fn record_live(
        &self,
        station: &StationSlug,
        stage_cm: u32,
        discharge_lps: u32,
    ) -> Option<ReadingId> {
        let stage_cm = i32::try_from(stage_cm)
            .ok()
            .filter(|s| *s <= MAX_STAGE_CM)?;
        let n = {
            let mut inner = self.lock();
            inner.live += 1;
            inner.live
        };
        let id = ReadingId::new(format!("{station}/live/{n}")).ok()?;
        self.record(&[Reading::new(id.clone(), stage_cm, discharge_lps)])
            .ok()
            .filter(|r| r.accepted == 1)
            .map(|_| id)
    }

    /// What the station serves.
    #[must_use]
    pub fn snapshot(&self, station: StationSlug) -> SketchSnapshot {
        let inner = self.lock();
        let [bloom, distinct, frequency, notes_union] = inner.sketches.to_hex();
        let rows = inner
            .hitters
            .top(HITTER_CAPACITY)
            .into_iter()
            .map(|h| HitterRow {
                discharge_lps: h.key,
                count: h.count,
                error: h.error,
            })
            .collect();
        let stage = QUANTILES
            .iter()
            .map(|&q| QuantileRow {
                q,
                value: inner.sketches.stage.quantile(q),
            })
            .collect();
        SketchSnapshot {
            station,
            readings: inner.record.clone(),
            replays: inner.replays,
            bloom_false_positives: inner.bloom_false_positives,
            bloom,
            distinct,
            frequency,
            notes_union,
            notes: inner.notes.iter().cloned().collect(),
            hitters: HitterTable {
                capacity: to_u64(HITTER_CAPACITY),
                total: inner.hitters.total(),
                rows,
            },
            sample: SampleView {
                capacity: to_u64(SAMPLE_CAPACITY),
                seen: inner.sample.seen(),
                items: inner.sample.as_slice().to_vec(),
            },
            stage,
        }
    }
}

impl Inner {
    /// Sort each reading as new or replayed. Nothing changes here.
    fn sort(&self, batch: &[Reading]) -> Vec<Verdict> {
        let mut in_batch = HashSet::new();
        batch
            .iter()
            .map(|reading| {
                let first_in_batch = in_batch.insert(&reading.id);
                if !self.sketches.bloom.contains(reading.id.as_str()) {
                    // No false negatives: the id is new to the record.
                    return if first_in_batch {
                        Verdict::New {
                            bloom_false_positive: false,
                        }
                    } else {
                        Verdict::Replay
                    };
                }
                if self.ids.contains(&reading.id) || !first_in_batch {
                    Verdict::Replay
                } else {
                    Verdict::New {
                        bloom_false_positive: true,
                    }
                }
            })
            .collect()
    }

    fn add(&mut self, reading: &Reading) {
        if let Some(note) = self.sketches.observe(reading) {
            if self.notes.len() == MAX_NOTES {
                self.notes.pop_front();
            }
            self.notes.push_back(NoteSketch {
                id: reading.id.clone(),
                text: reading.note.clone().unwrap_or_default(),
                minhash: hex::encode(note.to_bytes()),
            });
        }
        self.hitters.observe(reading.discharge_lps);
        self.sample.offer(reading.id.clone());
        self.ids.insert(reading.id.clone());
        self.record.push(reading.clone());
    }
}
