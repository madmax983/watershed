//! Entries 4 and 40: `drift::compare` runs a two-sample KS test on two
//! `DdSketch`es, and `Drift` tells a slowdown from a speedup.

use autumn_sketch::quantiles::DdSketch;
use proptest::prelude::*;
use watershed_station::sketches::DD_ACCURACY;
use watershed_station::sketches::exact::{DriftReport, SIGNIFICANCE, drift_report};

fn sketch(values: impl IntoIterator<Item = f64>) -> DdSketch {
    let mut s = DdSketch::new(DD_ACCURACY);
    for v in values {
        s.observe(v);
    }
    s
}

fn latency(scale: f64) -> DdSketch {
    sketch((1..=1_000).map(|ms| f64::from(ms) * scale))
}

fn report(baseline: &DdSketch, candidate: &DdSketch) -> DriftReport {
    drift_report(baseline, candidate, SIGNIFICANCE)
        .expect("one accuracy")
        .expect("both have samples")
}

#[test]
fn one_and_a_half_times_the_latency_is_a_significant_slowdown() {
    let d = report(&latency(1.0), &latency(1.5));
    assert!(d.significant, "{d:?}");
    assert!(d.significant_slowdown, "{d:?}");
    assert!(d.slowdown > 0.0);
    assert!(
        d.speedup.abs() < f64::EPSILON,
        "speedup is 0 on the slow case: {d:?}"
    );
    assert!((d.distance - d.slowdown).abs() < f64::EPSILON);
    assert_eq!((d.baseline_count, d.candidate_count), (1_000, 1_000));
}

#[test]
fn the_reversed_comparison_is_significant_but_not_a_slowdown() {
    let d = report(&latency(1.5), &latency(1.0));
    assert!(d.significant, "{d:?}");
    assert!(
        !d.significant_slowdown,
        "a faster candidate never fails: {d:?}"
    );
    assert!(d.speedup > 0.0);
    assert!(d.slowdown.abs() < f64::EPSILON);
}

#[test]
fn the_same_stream_is_not_significant() {
    let d = report(&latency(1.0), &latency(1.0));
    assert!(!d.significant && !d.significant_slowdown, "{d:?}");
    assert!(d.distance.abs() < f64::EPSILON);
}

#[test]
fn a_small_shift_below_the_critical_distance_is_not_significant() {
    // Boundary: one value in a thousand moves, far under the critical gap.
    let d = report(
        &latency(1.0),
        &sketch((1..=1_000).map(|ms| f64::from(ms.max(2)))),
    );
    assert!(d.distance < d.critical, "{d:?}");
    assert!(!d.significant, "{d:?}");
}

#[test]
fn a_slower_median_under_an_unchanged_p99_is_caught() {
    // The changelog: a shape change that a single percentile hides.
    let base = sketch((1..=1_000).map(f64::from));
    let cand = sketch((1..=1_000).map(|ms| {
        let v = f64::from(ms);
        if ms <= 900 { v.mul_add(0.5, 400.0) } else { v }
    }));
    assert_eq!(base.quantile(0.99), cand.quantile(0.99));
    let d = report(&base, &cand);
    assert!(d.significant_slowdown, "{d:?}");
}

#[test]
fn an_empty_sketch_gives_no_drift() {
    let empty = DdSketch::new(DD_ACCURACY);
    assert!(
        drift_report(&empty, &latency(1.0), SIGNIFICANCE)
            .expect("one accuracy")
            .is_none()
    );
    assert!(
        drift_report(&latency(1.0), &empty, SIGNIFICANCE)
            .expect("one accuracy")
            .is_none()
    );
}

#[test]
fn sketches_of_two_accuracies_are_refused() {
    let other = DdSketch::new(DD_ACCURACY * 2.0);
    assert!(drift_report(&latency(1.0), &other, SIGNIFICANCE).is_err());
}

/// The exact two-sample KS distances: (two-sided, slowdown, speedup).
fn exact_ks(a: &[f64], b: &[f64]) -> (f64, f64, f64) {
    let mut points: Vec<f64> = a.iter().chain(b).copied().collect();
    points.sort_by(f64::total_cmp);
    let cdf = |xs: &[f64], x: f64| {
        let n = xs.iter().filter(|v| **v <= x).count();
        f64::from(u32::try_from(n).expect("small"))
            / f64::from(u32::try_from(xs.len()).expect("small"))
    };
    let (mut slow, mut fast) = (0.0_f64, 0.0_f64);
    for x in points {
        let gap = cdf(a, x) - cdf(b, x);
        slow = slow.max(gap);
        fast = fast.max(-gap);
    }
    (slow.max(fast), slow, fast)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Bucketing never makes a distance larger than the exact one.
    #[test]
    fn sketch_distances_are_never_larger_than_the_exact_ones(
        a in prop::collection::vec(0.0f64..10_000.0, 1..200),
        b in prop::collection::vec(0.0f64..10_000.0, 1..200),
    ) {
        let d = report(&sketch(a.iter().copied()), &sketch(b.iter().copied()));
        let (two, slow, fast) = exact_ks(&a, &b);
        let tiny = 1e-12;
        prop_assert!(d.distance <= two + tiny, "{} > {}", d.distance, two);
        prop_assert!(d.slowdown <= slow + tiny, "{} > {}", d.slowdown, slow);
        prop_assert!(d.speedup <= fast + tiny, "{} > {}", d.speedup, fast);
    }

    /// A candidate that is only faster never fails the slowdown test.
    #[test]
    fn a_faster_candidate_never_fails(
        a in prop::collection::vec(1.0f64..10_000.0, 1..200),
        factor in 0.1f64..1.0,
    ) {
        let d = report(&sketch(a.iter().copied()), &sketch(a.iter().map(|v| v * factor)));
        prop_assert!(!d.significant_slowdown, "{:?}", d);
        prop_assert!(d.slowdown.abs() < 1e-12, "{:?}", d);
    }
}
