//! Exact answers and the bounds that each sketch reports.
//!
//! The confluence compares each sketch answer with the exact answer from
//! the raw readings. These functions are pure.

use std::collections::{BTreeMap, BTreeSet};

use autumn_sketch::drift;
use autumn_sketch::quantiles::{DdSketch, IncompatibleSketch};
use serde::Serialize;

use super::snapshot::HitterTable;
use super::{to_f64, to_u64};

/// A standard-error bound is checked at this many standard errors.
pub const SIGMAS: f64 = 3.0;
/// The significance of the drift tests: a 1 % false-alarm rate.
pub const SIGNIFICANCE: f64 = 0.01;
/// Two notes are near duplicates at this estimated Jaccard similarity.
pub const NEAR_DUPLICATE: f64 = 0.5;

/// The word shingles of a text, as `MinHash::of_text` makes them: runs of
/// `width` words, in lower case, with no punctuation. A text with fewer
/// words is one shingle.
pub type Shingles = BTreeSet<Vec<String>>;

/// The exact shingles of `text`.
#[must_use]
pub fn shingles(text: &str, width: usize) -> Shingles {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return Shingles::new();
    }
    let width = width.clamp(1, words.len());
    words.windows(width).map(<[String]>::to_vec).collect()
}

/// The exact Jaccard similarity. Two empty sets are the same set.
#[must_use]
pub fn jaccard(a: &Shingles, b: &Shingles) -> f64 {
    let union = a.union(b).count();
    if union == 0 {
        return 1.0;
    }
    to_f64(to_u64(a.intersection(b).count())) / to_f64(to_u64(union))
}

/// The exact sample at quantile `q` of sorted values: rank
/// `floor(q * (n - 1))`, as `DdSketch::quantile` ranks.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the rank is a whole number from 0 to n - 1"
)]
pub fn quantile(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() || q.is_nan() {
        return None;
    }
    let last = sorted.len() - 1;
    let rank = (q.clamp(0.0, 1.0) * to_f64(to_u64(last))).floor() as usize;
    sorted.get(rank.min(last)).copied()
}

/// Whether `estimate` is within relative accuracy `alpha` of `truth`.
#[must_use]
pub fn within_relative(estimate: f64, truth: f64, alpha: f64) -> bool {
    // A tiny slack absorbs the rounding of `exp` and `ln`.
    (estimate - truth).abs() <= alpha.mul_add(truth.abs(), 1e-9) * (1.0 + 1e-9)
}

/// Whether `estimate` is within [`SIGMAS`] standard errors of `truth`.
#[must_use]
pub fn within_sigmas(estimate: f64, truth: f64, standard_error: f64) -> bool {
    (estimate - truth).abs() <= SIGMAS * standard_error
}

/// Whether a distinct count is within [`SIGMAS`] relative standard errors,
/// plus one count.
///
/// The standard error is for a large count. At a small count, two keys in
/// one register cost one whole count, so the check allows one more.
#[must_use]
pub fn distinct_within(estimate: u64, exact: u64, standard_error: f64) -> bool {
    let truth = to_f64(exact);
    (to_f64(estimate) - truth).abs() <= SIGMAS.mul_add(standard_error * truth, 1.0)
}

/// The most of `trials` that may fail at rate `p`: the mean plus
/// [`SIGMAS`] binomial standard deviations, rounded up.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a non-negative count below u64::MAX"
)]
pub fn binomial_allowance(trials: u64, p: f64) -> u64 {
    let p = p.clamp(0.0, 1.0);
    let n = to_f64(trials);
    let mean = n * p;
    SIGMAS.mul_add((mean * (1.0 - p)).sqrt(), mean).ceil() as u64
}

/// One discharge's bounds across several Space-Saving tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CombinedHitter {
    /// The discharge, in litres per second.
    pub discharge_lps: u32,
    /// The total is at least this.
    pub lower: u64,
    /// The total is at most this.
    pub upper: u64,
}

/// Add up Space-Saving tables, which have no merge.
///
/// A row gives `count - error` to `count`. A key that a full table does not
/// hold has at most that table's smallest count. A table that is not full
/// holds every key it saw. Rows come out by `upper`, highest first.
#[must_use]
pub fn combine_hitters(tables: &[HitterTable]) -> Vec<CombinedHitter> {
    let keys: BTreeSet<u32> = tables
        .iter()
        .flat_map(|t| t.rows.iter().map(|r| r.discharge_lps))
        .collect();
    let mut out: Vec<CombinedHitter> = keys
        .into_iter()
        .map(|key| {
            let (mut lower, mut upper) = (0_u64, 0_u64);
            for table in tables {
                if let Some(row) = table.rows.iter().find(|r| r.discharge_lps == key) {
                    lower = lower.saturating_add(row.count.saturating_sub(row.error));
                    upper = upper.saturating_add(row.count);
                } else if to_u64(table.rows.len()) >= table.capacity {
                    let floor = table.rows.iter().map(|r| r.count).min().unwrap_or(0);
                    upper = upper.saturating_add(floor);
                }
            }
            CombinedHitter {
                discharge_lps: key,
                lower,
                upper,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.upper
            .cmp(&a.upper)
            .then(a.discharge_lps.cmp(&b.discharge_lps))
    });
    out
}

/// The exact count of each value.
#[must_use]
pub fn counts<K: Ord>(values: impl IntoIterator<Item = K>) -> BTreeMap<K, u64> {
    let mut out = BTreeMap::new();
    for v in values {
        *out.entry(v).or_insert(0) += 1;
    }
    out
}

/// What `drift::compare` says about a candidate against a baseline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct DriftReport {
    /// The two-sided KS distance.
    pub distance: f64,
    /// How far the candidate moved toward larger values.
    pub slowdown: f64,
    /// How far the candidate moved toward smaller values.
    pub speedup: f64,
    /// The two-sided critical distance at the significance.
    pub critical: f64,
    /// The one-sided critical distance at the significance.
    pub one_sided_critical: f64,
    /// The two-sided test fails.
    pub significant: bool,
    /// The one-sided slowdown test fails.
    pub significant_slowdown: bool,
    /// Samples in the baseline.
    pub baseline_count: u64,
    /// Samples in the candidate.
    pub candidate_count: u64,
}

/// Compare two stage or latency sketches.
///
/// `Ok(None)` when either sketch is empty.
///
/// # Errors
///
/// [`IncompatibleSketch`] when the accuracies differ.
pub fn drift_report(
    baseline: &DdSketch,
    candidate: &DdSketch,
    significance: f64,
) -> Result<Option<DriftReport>, IncompatibleSketch> {
    Ok(drift::compare(baseline, candidate)?.map(|d| DriftReport {
        distance: d.distance(),
        slowdown: d.slowdown(),
        speedup: d.speedup(),
        critical: d.critical_distance(significance),
        one_sided_critical: d.one_sided_critical_distance(significance),
        significant: d.is_significant(significance),
        significant_slowdown: d.is_significant_slowdown(significance),
        baseline_count: d.baseline_count(),
        candidate_count: d.candidate_count(),
    }))
}
