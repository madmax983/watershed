//! The river report: each merged answer beside the exact one. Pure.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use autumn_sketch::minhash::MinHash;
use serde::Serialize;
use watershed_station::sketches::exact::{
    self, NEAR_DUPLICATE, SIGMAS, binomial_allowance, combine_hitters, distinct_within,
    within_relative, within_sigmas,
};
use watershed_station::sketches::{
    CMS_DELTA, DD_ACCURACY, Mergeable, NOTE_SLOTS, QUANTILES, Reading, ReadingId, STAGE_OFFSET_CM,
    SketchError, SketchSnapshot, stage_value,
};

/// Ids the confluence asks the merged Bloom filter about. None was offered.
pub const PROBES: u32 = 2_000;
/// The most field notes the report compares pair by pair.
pub const MAX_PAIR_NOTES: usize = 200;
/// The report lists a note pair at this similarity or more.
pub const LISTED_PAIR: f64 = 0.2;
/// The most frequency rows the report lists.
pub const FREQUENCY_ROWS: usize = 8;

/// What the station merge of a Space-Saving table is.
pub const HITTER_MERGE: &str =
    "autumn-sketch 0.12.0 has no Space-Saving merge; the confluence adds each station's row bounds";
/// What the station merge of a reservoir is.
pub const SAMPLE_MERGE: &str = "not merged: a served sample cannot be rebuilt with its seen count, and Reservoir::merge is random";
/// What bound a reservoir reports.
pub const SAMPLE_BOUND: &str =
    "none: only len == min(seen, capacity) and every item offered are checked";

/// One station's line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StationLine {
    /// The station.
    pub station: String,
    /// Readings in its record.
    pub readings: u64,
    /// Replays it flagged and did not record.
    pub replays: u64,
    /// Bloom answers "probably seen" that the record refuted.
    pub bloom_false_positives: u64,
    /// Items its reservoir saw.
    pub sample_seen: u64,
    /// Items its reservoir holds.
    pub sample_len: u64,
    /// The sample holds `min(seen, capacity)` items, each offered.
    pub sample_ok: bool,
    /// Its own stage quantiles equal those of the sketch rebuilt here.
    pub stage_agrees: bool,
}

/// `HyperLogLog`: distinct discharges.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DistinctLine {
    /// The merged estimate.
    pub estimate: u64,
    /// The exact count.
    pub exact: u64,
    /// The relative standard error that the sketch reports.
    pub standard_error: f64,
    /// The allowed error: three standard errors of the exact count.
    pub bound: f64,
    /// The estimate is within the bound.
    pub within: bool,
    /// The merged sketch equals the sketch of the merged stream.
    pub merged_equals_stream: bool,
}

/// One stage frequency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FrequencyRow {
    /// The stage, in centimetres.
    pub stage_cm: i32,
    /// The merged estimate.
    pub estimate: u64,
    /// The exact count.
    pub exact: u64,
}

/// Count-Min: how often each stage occurs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FrequencyLine {
    /// Readings counted.
    pub total: u64,
    /// Distinct stages.
    pub keys: u64,
    /// The overcount bound that the sketch reports.
    pub error_bound: u64,
    /// The chance that one key is over the bound.
    pub delta: f64,
    /// No estimate is under the exact count.
    pub never_under: bool,
    /// Keys whose overcount is over the bound.
    pub over_bound: u64,
    /// Keys allowed over the bound: a binomial allowance at `delta`.
    pub allowed_over: u64,
    /// Never under, and not too many keys over.
    pub within: bool,
    /// The merged sketch equals the sketch of the merged stream.
    pub merged_equals_stream: bool,
    /// The most frequent stages.
    pub rows: Vec<FrequencyRow>,
}

/// Bloom: reading ids seen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MembershipLine {
    /// Ids in the records.
    pub ids: u64,
    /// Recorded ids that the filter misses. Must be 0.
    pub false_negatives: u64,
    /// Fresh ids asked about.
    pub probes: u64,
    /// Fresh ids that the filter says it saw.
    pub probe_hits: u64,
    /// The false-positive rate that the filter reports at its fill.
    pub false_positive_rate: f64,
    /// Hits allowed: a binomial allowance at that rate.
    pub allowed_hits: u64,
    /// No false negative, and not too many hits.
    pub within: bool,
    /// The merged sketch equals the sketch of the merged stream.
    pub merged_equals_stream: bool,
}

/// One stage quantile.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StageRow {
    /// The quantile.
    pub q: f64,
    /// The merged estimate, in centimetres.
    pub estimate_cm: f64,
    /// The exact sample at the rank, in centimetres.
    pub exact_cm: f64,
    /// Within the relative accuracy, on the offset scale.
    pub within: bool,
}

/// `DdSketch`: stage quantiles.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StageLine {
    /// The relative accuracy, on the offset scale.
    pub relative_accuracy: f64,
    /// The offset added to each stage.
    pub offset_cm: i32,
    /// The quantiles.
    pub rows: Vec<StageRow>,
    /// Each station's own answers equal those of its rebuilt sketch.
    pub stations_agree: bool,
    /// Every row within, and the stations agree.
    pub within: bool,
    /// The merged sketch equals the sketch of the merged stream.
    pub merged_equals_stream: bool,
}

/// One discharge across the Space-Saving tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HitterCheck {
    /// The discharge.
    pub discharge_lps: u32,
    /// The lower bound.
    pub lower: u64,
    /// The upper bound.
    pub upper: u64,
    /// The exact count.
    pub exact: u64,
    /// `lower <= exact <= upper`.
    pub within: bool,
}

/// Space-Saving: the heavy discharges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HitterLine {
    /// How the tables combine.
    pub merge: &'static str,
    /// Every combined row.
    pub rows: Vec<HitterCheck>,
    /// Every row within.
    pub within: bool,
}

/// Reservoir: the samples.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SampleLine {
    /// How the samples combine.
    pub merge: &'static str,
    /// The bound a reservoir reports.
    pub bound: &'static str,
    /// Every station's sample is consistent.
    pub within: bool,
}

/// One pair of field notes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NotePair {
    /// `station/reading` of the first note.
    pub a: String,
    /// `station/reading` of the second note.
    pub b: String,
    /// The `MinHash` estimate.
    pub estimate: f64,
    /// The exact shingle Jaccard.
    pub exact: f64,
    /// Within three standard errors.
    pub within: bool,
    /// The estimate is at least [`NEAR_DUPLICATE`].
    pub near_duplicate: bool,
}

/// `MinHash`: field notes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NotesLine {
    /// Notes compared.
    pub notes: u64,
    /// Slots per note.
    pub slots: u64,
    /// The standard error that the sketch reports.
    pub standard_error: f64,
    /// The allowed error: three standard errors.
    pub bound: f64,
    /// Pairs at [`LISTED_PAIR`] or more, by either answer.
    pub pairs: Vec<NotePair>,
    /// Every pair within, listed or not.
    pub within: bool,
    /// The merged union equals the sketch of every note.
    pub merged_equals_stream: bool,
}

/// The merged sketches of the basin beside the exact answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RiverReport {
    /// Each station that answered.
    pub stations: Vec<StationLine>,
    /// Stations that did not answer.
    pub missing: Vec<String>,
    /// Readings in every record.
    pub readings: u64,
    /// `HyperLogLog`.
    pub distinct: DistinctLine,
    /// Count-Min.
    pub frequency: FrequencyLine,
    /// Bloom.
    pub membership: MembershipLine,
    /// `DdSketch`.
    pub stage: StageLine,
    /// Space-Saving.
    pub hitters: HitterLine,
    /// Reservoir.
    pub samples: SampleLine,
    /// `MinHash`.
    pub notes: NotesLine,
    /// R8: every line within, and every exact merge equal.
    pub within: bool,
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Build the report from the snapshots of the stations that answered.
///
/// # Errors
///
/// [`SketchError`] when a snapshot does not decode or has another shape.
pub fn river_report(snaps: &[SketchSnapshot]) -> Result<RiverReport, SketchError> {
    let mut merged = Mergeable::empty();
    let mut stations = Vec::new();
    for snap in snaps {
        let own = Mergeable::from_snapshot(snap)?;
        merged.merge(&own)?;
        stations.push(station_line(snap, &own));
    }
    let all: Vec<&Reading> = snaps.iter().flat_map(|s| &s.readings).collect();
    let stream = Mergeable::of_readings(all.iter().copied());
    let stage = stage_line(&merged, &all, &stations, &stream);
    let distinct = distinct_line(&merged, &all, &stream);
    let frequency = frequency_line(&merged, &all, &stream);
    let membership = membership_line(&merged, &all, &stream);
    let hitters = hitter_line(snaps, &all);
    let samples = SampleLine {
        merge: SAMPLE_MERGE,
        bound: SAMPLE_BOUND,
        within: stations.iter().all(|s| s.sample_ok),
    };
    let notes = notes_line(snaps, &merged, &stream)?;
    let within = distinct.within
        && distinct.merged_equals_stream
        && frequency.within
        && frequency.merged_equals_stream
        && membership.within
        && membership.merged_equals_stream
        && stage.within
        && stage.merged_equals_stream
        && hitters.within
        && samples.within
        && notes.within
        && notes.merged_equals_stream;
    Ok(RiverReport {
        stations,
        missing: Vec::new(),
        readings: count(all.len()),
        distinct,
        frequency,
        membership,
        stage,
        hitters,
        samples,
        notes,
        within,
    })
}

fn station_line(snap: &SketchSnapshot, own: &Mergeable) -> StationLine {
    let ids: HashSet<&ReadingId> = snap.readings.iter().map(|r| &r.id).collect();
    let sample_len = count(snap.sample.items.len());
    let sample_ok = sample_len == snap.sample.seen.min(snap.sample.capacity)
        && snap.sample.items.iter().all(|i| ids.contains(i));
    let stage_agrees = snap.stage.len() == QUANTILES.len()
        && snap.stage.iter().zip(QUANTILES).all(|(row, q)| {
            row.q.to_bits() == q.to_bits()
                && match (row.value, own.stage.quantile(q)) {
                    // JSON can move a float by one unit in the last place.
                    (Some(a), Some(b)) => within_relative(a, b, 1e-12),
                    (None, None) => true,
                    _ => false,
                }
        });
    StationLine {
        station: snap.station.as_str().to_owned(),
        readings: count(snap.readings.len()),
        replays: snap.replays,
        bloom_false_positives: snap.bloom_false_positives,
        sample_seen: snap.sample.seen,
        sample_len,
        sample_ok,
        stage_agrees,
    }
}

fn distinct_line(merged: &Mergeable, all: &[&Reading], stream: &Mergeable) -> DistinctLine {
    let exact = count(
        all.iter()
            .map(|r| r.discharge_lps)
            .collect::<BTreeSet<_>>()
            .len(),
    );
    let estimate = merged.distinct.estimate();
    let standard_error = merged.distinct.standard_error();
    #[allow(
        clippy::cast_precision_loss,
        reason = "a distinct count far below 2^53"
    )]
    let bound = SIGMAS * standard_error * exact as f64;
    DistinctLine {
        estimate,
        exact,
        standard_error,
        bound,
        within: distinct_within(estimate, exact, standard_error),
        merged_equals_stream: merged.distinct == stream.distinct,
    }
}

fn frequency_line(merged: &Mergeable, all: &[&Reading], stream: &Mergeable) -> FrequencyLine {
    let counts = exact::counts(all.iter().map(|r| r.stage_cm));
    let error_bound = merged.frequency.error_bound();
    let (mut never_under, mut over_bound) = (true, 0_u64);
    let mut rows: Vec<FrequencyRow> = counts
        .iter()
        .map(|(&stage_cm, &exact)| {
            let estimate = merged.frequency.estimate(&stage_cm);
            never_under &= estimate >= exact;
            if estimate.saturating_sub(exact) > error_bound {
                over_bound += 1;
            }
            FrequencyRow {
                stage_cm,
                estimate,
                exact,
            }
        })
        .collect();
    rows.sort_by(|a, b| b.exact.cmp(&a.exact).then(a.stage_cm.cmp(&b.stage_cm)));
    rows.truncate(FREQUENCY_ROWS);
    let keys = count(counts.len());
    let allowed_over = binomial_allowance(keys, CMS_DELTA);
    FrequencyLine {
        total: merged.frequency.total(),
        keys,
        error_bound,
        delta: CMS_DELTA,
        never_under,
        over_bound,
        allowed_over,
        within: never_under && over_bound <= allowed_over,
        merged_equals_stream: merged.frequency == stream.frequency,
        rows,
    }
}

fn membership_line(merged: &Mergeable, all: &[&Reading], stream: &Mergeable) -> MembershipLine {
    let ids: HashSet<&str> = all.iter().map(|r| r.id.as_str()).collect();
    let false_negatives = count(ids.iter().filter(|id| !merged.bloom.contains(**id)).count());
    let fresh: Vec<String> = (0..PROBES)
        .map(|i| format!("probe/{i}"))
        .filter(|id| !ids.contains(id.as_str()))
        .collect();
    let probe_hits = count(
        fresh
            .iter()
            .filter(|id| merged.bloom.contains(id.as_str()))
            .count(),
    );
    let probes = count(fresh.len());
    let false_positive_rate = merged.bloom.false_positive_rate();
    let allowed_hits = binomial_allowance(probes, false_positive_rate);
    MembershipLine {
        ids: count(ids.len()),
        false_negatives,
        probes,
        probe_hits,
        false_positive_rate,
        allowed_hits,
        within: false_negatives == 0 && probe_hits <= allowed_hits,
        merged_equals_stream: merged.bloom == stream.bloom,
    }
}

fn stage_line(
    merged: &Mergeable,
    all: &[&Reading],
    stations: &[StationLine],
    stream: &Mergeable,
) -> StageLine {
    let mut values: Vec<f64> = all.iter().map(|r| stage_value(r.stage_cm)).collect();
    values.sort_by(f64::total_cmp);
    let offset = f64::from(STAGE_OFFSET_CM);
    let rows: Vec<StageRow> = QUANTILES
        .iter()
        .filter_map(|&q| {
            let estimate = merged.stage.quantile(q)?;
            let truth = exact::quantile(&values, q)?;
            Some(StageRow {
                q,
                estimate_cm: estimate - offset,
                exact_cm: truth - offset,
                within: within_relative(estimate, truth, DD_ACCURACY),
            })
        })
        .collect();
    let stations_agree = stations.iter().all(|s| s.stage_agrees);
    let rows_within =
        rows.iter().all(|r| r.within) && (rows.len() == QUANTILES.len() || all.is_empty());
    StageLine {
        relative_accuracy: DD_ACCURACY,
        offset_cm: STAGE_OFFSET_CM,
        rows,
        stations_agree,
        within: rows_within && stations_agree,
        merged_equals_stream: merged.stage == stream.stage,
    }
}

fn hitter_line(snaps: &[SketchSnapshot], all: &[&Reading]) -> HitterLine {
    let tables: Vec<_> = snaps.iter().map(|s| s.hitters.clone()).collect();
    let exact: BTreeMap<u32, u64> = exact::counts(all.iter().map(|r| r.discharge_lps));
    let rows: Vec<HitterCheck> = combine_hitters(&tables)
        .into_iter()
        .map(|h| {
            let truth = exact.get(&h.discharge_lps).copied().unwrap_or(0);
            HitterCheck {
                discharge_lps: h.discharge_lps,
                lower: h.lower,
                upper: h.upper,
                exact: truth,
                within: h.lower <= truth && truth <= h.upper,
            }
        })
        .collect();
    HitterLine {
        merge: HITTER_MERGE,
        within: rows.iter().all(|r| r.within),
        rows,
    }
}

struct Note {
    name: String,
    sketch: MinHash,
    shingles: exact::Shingles,
}

fn notes_line(
    snaps: &[SketchSnapshot],
    merged: &Mergeable,
    stream: &Mergeable,
) -> Result<NotesLine, SketchError> {
    let mut notes = Vec::new();
    for snap in snaps {
        for note in &snap.notes {
            let bytes =
                hex::decode(&note.minhash).map_err(|_| SketchError::Decode { sketch: "note" })?;
            let sketch =
                MinHash::from_bytes(&bytes).ok_or(SketchError::Decode { sketch: "note" })?;
            notes.push(Note {
                name: format!("{}/{}", snap.station, note.id),
                sketch,
                shingles: exact::shingles(&note.text, watershed_station::sketches::NOTE_WIDTH),
            });
        }
    }
    let skip = notes.len().saturating_sub(MAX_PAIR_NOTES);
    let notes: Vec<Note> = notes.into_iter().skip(skip).collect();
    let standard_error = MinHash::new(NOTE_SLOTS).standard_error();
    let (mut pairs, mut within) = (Vec::new(), true);
    for (i, a) in notes.iter().enumerate() {
        for b in notes.iter().skip(i + 1) {
            let estimate = a
                .sketch
                .jaccard(&b.sketch)
                .map_err(|_| SketchError::Shape { sketch: "note" })?;
            let truth = exact::jaccard(&a.shingles, &b.shingles);
            let ok = within_sigmas(estimate, truth, standard_error);
            within &= ok;
            if estimate >= LISTED_PAIR || truth >= LISTED_PAIR {
                pairs.push(NotePair {
                    a: a.name.clone(),
                    b: b.name.clone(),
                    estimate,
                    exact: truth,
                    within: ok,
                    near_duplicate: estimate >= NEAR_DUPLICATE,
                });
            }
        }
    }
    Ok(NotesLine {
        notes: count(notes.len()),
        slots: count(NOTE_SLOTS),
        standard_error,
        bound: SIGMAS * standard_error,
        pairs,
        within,
        merged_equals_stream: merged.notes == stream.notes,
    })
}
