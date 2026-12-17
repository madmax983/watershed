//! R8: each sketch's error is within the bound it reports.
//!
//! `HyperLogLog` and `MinHash` report a standard error, so the check is three
//! standard errors. Count-Min holds its bound with probability `1 - delta`
//! per key, so the check allows a binomial share of keys over it.

use std::collections::{BTreeMap, BTreeSet};

use autumn_sketch::minhash::MinHash;
use autumn_sketch::quantiles::DdSketch;
use autumn_sketch::reservoir::Reservoir;
use proptest::prelude::*;
use watershed_station::sketches::exact::{
    self, SIGMAS, binomial_allowance, combine_hitters, within_relative, within_sigmas,
};
use watershed_station::sketches::{
    CMS_DELTA, DD_ACCURACY, HITTER_CAPACITY, Mergeable, NOTE_SLOTS, NOTE_WIDTH, QUANTILES, Reading,
    stage_value,
};

use crate::common::{readings, snapshot_of, stream};

fn sorted_stage(readings: &[Reading]) -> Vec<f64> {
    let mut values: Vec<f64> = readings.iter().map(|r| stage_value(r.stage_cm)).collect();
    values.sort_by(f64::total_cmp);
    values
}

fn assert_all_bounds(readings: &[Reading]) {
    let snap = snapshot_of("alder", readings);
    let sketches = Mergeable::from_snapshot(&snap).expect("decodes");

    // HyperLogLog: distinct discharges within three standard errors.
    let distinct: BTreeSet<u32> = readings.iter().map(|r| r.discharge_lps).collect();
    let exact_distinct = u64::try_from(distinct.len()).expect("small");
    let se = sketches.distinct.standard_error();
    assert!(
        exact::distinct_within(sketches.distinct.estimate(), exact_distinct, se),
        "hll {} vs {exact_distinct}",
        sketches.distinct.estimate()
    );

    // Count-Min: never under; over the bound for at most a delta share.
    let mut counts: BTreeMap<i32, u64> = BTreeMap::new();
    for r in readings {
        *counts.entry(r.stage_cm).or_default() += 1;
    }
    let bound = sketches.frequency.error_bound();
    let mut over = 0;
    for (stage, exact) in &counts {
        let estimate = sketches.frequency.estimate(stage);
        assert!(estimate >= *exact, "cms undercounts {stage}");
        if estimate - exact > bound {
            over += 1;
        }
    }
    let keys = u64::try_from(counts.len()).expect("small");
    assert!(
        over <= binomial_allowance(keys, CMS_DELTA),
        "{over} keys over the bound"
    );

    // DdSketch: each quantile within the relative accuracy of the sample at
    // its rank.
    let values = sorted_stage(readings);
    for q in QUANTILES {
        match (sketches.stage.quantile(q), exact::quantile(&values, q)) {
            (Some(estimate), Some(truth)) => assert!(
                within_relative(estimate, truth, DD_ACCURACY),
                "q{q}: {estimate} vs {truth}"
            ),
            (None, None) => {}
            other => panic!("q{q}: {other:?}"),
        }
    }

    // Bloom: no false negatives.
    assert!(
        readings
            .iter()
            .all(|r| sketches.bloom.contains(r.id.as_str()))
    );

    // Space-Saving: the exact count is inside each row's bounds.
    let mut by_discharge: BTreeMap<u32, u64> = BTreeMap::new();
    for r in readings {
        *by_discharge.entry(r.discharge_lps).or_default() += 1;
    }
    for row in combine_hitters(std::slice::from_ref(&snap.hitters)) {
        let truth = by_discharge.get(&row.discharge_lps).copied().unwrap_or(0);
        assert!(
            row.lower <= truth && truth <= row.upper,
            "{row:?} vs {truth}"
        );
    }
}

#[test]
fn every_sketch_is_within_its_bound_on_a_fixed_stream() {
    assert_all_bounds(&readings("fixed", 3_000));
}

#[test]
fn an_empty_stream_is_within_every_bound() {
    assert_all_bounds(&[]);
}

#[test]
fn a_single_reading_is_within_every_bound() {
    assert_all_bounds(&readings("one", 1));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// R8 over generated reading streams.
    #[test]
    fn every_sketch_is_within_its_bound(stream in stream(1_500)) {
        assert_all_bounds(&stream);
    }
}

#[test]
fn every_key_over_total_over_capacity_stays_in_the_hitter_table() {
    // The changelog: "Every key over total / capacity stays in the table".
    let mut batch = readings("noise", 2_000);
    for (i, r) in batch.iter_mut().enumerate() {
        if i % 5 == 0 {
            r.discharge_lps = 9_999;
        }
    }
    let snap = snapshot_of("birch", &batch);
    let total = snap.hitters.total;
    let heavy = batch.iter().filter(|r| r.discharge_lps == 9_999).count();
    assert!(u64::try_from(heavy).expect("small") * HITTER_CAPACITY_U64 > total);
    assert!(
        snap.hitters
            .rows
            .iter()
            .any(|row| row.discharge_lps == 9_999)
    );
}

const HITTER_CAPACITY_U64: u64 = HITTER_CAPACITY as u64;

fn words(seed: u64, n: usize) -> Vec<String> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            format!("w{}", (x >> 33) % 5_000)
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// `MinHash` estimates the exact shingle Jaccard within three standard
    /// errors, for texts from equal to unrelated.
    #[test]
    fn minhash_is_within_three_standard_errors(
        seed in any::<u64>(),
        len in 1usize..80,
        edits in 0usize..80,
    ) {
        let a = words(seed, len);
        let mut b = a.clone();
        let other = words(seed ^ 0xdead_beef, edits);
        for (i, w) in other.into_iter().enumerate() {
            let at = (i * 7) % b.len().max(1);
            if i % 2 == 0 { b.insert(at, w); } else if let Some(slot) = b.get_mut(at) { *slot = w; }
        }
        let (ta, tb) = (a.join(" "), b.join(" "));
        let estimate = MinHash::of_text(&ta, NOTE_WIDTH, NOTE_SLOTS)
            .jaccard(&MinHash::of_text(&tb, NOTE_WIDTH, NOTE_SLOTS))
            .expect("same slots");
        let truth = exact::jaccard(
            &exact::shingles(&ta, NOTE_WIDTH),
            &exact::shingles(&tb, NOTE_WIDTH),
        );
        let se = MinHash::new(NOTE_SLOTS).standard_error();
        prop_assert!(within_sigmas(estimate, truth, se), "{estimate} vs {truth}");
    }
}

#[test]
fn two_near_identical_field_notes_pair_and_unrelated_notes_do_not() {
    let a = "the river rose two metres overnight at the gauge below the mill";
    let b = "the river rose two metres overnight at the old gauge below the mill";
    let c = "ice formed on the weir and the logger battery ran flat";
    let j = |x: &str, y: &str| {
        MinHash::of_text(x, NOTE_WIDTH, NOTE_SLOTS)
            .jaccard(&MinHash::of_text(y, NOTE_WIDTH, NOTE_SLOTS))
            .expect("same slots")
    };
    assert!(j(a, b) >= exact::NEAR_DUPLICATE, "{}", j(a, b));
    assert!(j(a, c) < exact::NEAR_DUPLICATE, "{}", j(a, c));
    assert!((j(a, a) - 1.0).abs() < f64::EPSILON);
}

#[test]
fn exact_shingles_follow_of_text() {
    // Case and punctuation do not count; a short text is one shingle.
    assert_eq!(
        exact::shingles("The River, rose!", 3),
        exact::shingles("the river rose", 3)
    );
    assert_eq!(exact::shingles("two words", 3).len(), 1);
    assert!(exact::shingles("  ,, ", 3).is_empty());
    // Two empty sets are the same set, as MinHash says.
    let empty = exact::shingles("", 3);
    assert!((exact::jaccard(&empty, &empty) - 1.0).abs() < f64::EPSILON);
    assert!(
        (MinHash::of_text("", 3, 64)
            .jaccard(&MinHash::of_text("", 3, 64))
            .expect("slots")
            - 1.0)
            .abs()
            < f64::EPSILON
    );
}

/// Regression: three distinct discharges gave an estimate of 2. Two of
/// them fell in one register. At a small count one collision costs one
/// whole count, so the check allows one count over three standard errors.
#[test]
fn distinct_within_allows_one_collision_at_a_small_count() {
    let se = 0.016;
    assert!(exact::distinct_within(2, 3, se));
    assert!(exact::distinct_within(4, 3, se));
    assert!(!exact::distinct_within(1, 3, se));
    assert!(exact::distinct_within(0, 0, se));
    assert!(!exact::distinct_within(2, 0, se));
    // A large count keeps the three-sigma relative bound.
    assert!(exact::distinct_within(1_048, 1_000, se));
    assert!(!exact::distinct_within(1_050, 1_000, se));
}

#[test]
fn exact_quantile_uses_the_floor_rank() {
    let values = [1.0, 2.0, 3.0, 4.0];
    assert_eq!(exact::quantile(&values, 0.0), Some(1.0));
    assert_eq!(exact::quantile(&values, 0.5), Some(2.0));
    assert_eq!(exact::quantile(&values, 0.99), Some(3.0));
    assert_eq!(exact::quantile(&values, 1.0), Some(4.0));
    assert_eq!(exact::quantile(&[], 0.5), None);
}

#[test]
fn binomial_allowance_has_a_floor_of_the_mean() {
    assert_eq!(binomial_allowance(0, 0.01), 0);
    assert!(binomial_allowance(200, 0.01) >= 2);
    assert!(binomial_allowance(200, 0.01) <= 7);
    assert_eq!(binomial_allowance(10, 0.0), 0);
}

/// Finding: `MinHash::standard_error()` is `1/sqrt(slots)`, which its doc
/// calls the worst case "reached at a similarity of 0.5". The binomial
/// standard error at 0.5 is `0.5/sqrt(slots)`: half of it. The measured
/// spread agrees with the binomial value.
#[test]
fn finding_minhash_standard_error_is_twice_the_measured_spread_at_one_half() {
    let mut estimates = Vec::new();
    for trial in 0..300_u32 {
        // Two sets of 300 keys that share 200: Jaccard 200 / 400 = 0.5.
        let mut a = MinHash::new(NOTE_SLOTS);
        let mut b = MinHash::new(NOTE_SLOTS);
        for k in 0..400_u32 {
            let key = (trial, k);
            if k < 300 {
                a.insert(&key);
            }
            if k >= 100 {
                b.insert(&key);
            }
        }
        estimates.push(a.jaccard(&b).expect("same slots"));
    }
    let n = f64::from(u32::try_from(estimates.len()).expect("small"));
    let mean = estimates.iter().sum::<f64>() / n;
    let spread = (estimates.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    let reported = MinHash::new(NOTE_SLOTS).standard_error();
    let binomial = 0.5 / f64::from(u32::try_from(NOTE_SLOTS).expect("small")).sqrt();
    assert!((mean - 0.5).abs() < 0.02, "mean {mean}");
    assert!(
        spread < 0.6 * reported,
        "spread {spread} vs reported {reported}"
    );
    assert!(
        (spread - binomial).abs() < 0.25 * binomial,
        "spread {spread} vs {binomial}"
    );
    assert!(
        SIGMAS * reported > 0.25,
        "three reported errors span a wide band"
    );
}

/// Finding (design flag 4): `DdSketch` drops a negative value without a
/// word. A stage below the datum is lost unless it is offset first.
#[test]
fn finding_ddsketch_drops_negative_values() {
    let mut sketch = DdSketch::new(DD_ACCURACY);
    sketch.observe(-12.0);
    sketch.observe(f64::NAN);
    assert_eq!(sketch.count(), 0);
    sketch.observe(stage_value(-12));
    assert_eq!(sketch.count(), 1);
}

/// Finding (design flag 3): a reservoir reports no error bound. The only
/// claims to check are its length and that each item was offered.
#[test]
fn finding_a_reservoir_reports_no_bound_only_its_length() {
    let mut sample = Reservoir::with_seed(8, 3);
    for i in 0..100_u32 {
        sample.offer(i);
    }
    assert_eq!(sample.len(), 8);
    assert_eq!(sample.seen(), 100);
    assert!(sample.as_slice().iter().all(|i| *i < 100));
}
