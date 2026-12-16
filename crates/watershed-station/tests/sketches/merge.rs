//! Entry 52: a merged sketch equals the sketch of the merged stream.
//!
//! This holds for Count-Min, `HyperLogLog`, Bloom, `MinHash` and `DdSketch`.
//! Space-Saving has no merge, and a reservoir merge is random.

use std::collections::BTreeMap;

use autumn_sketch::distinct::HyperLogLog;
use autumn_sketch::reservoir::Reservoir;
use proptest::prelude::*;
use watershed_station::sketches::exact::combine_hitters;
use watershed_station::sketches::{
    HitterRow, HitterTable, Mergeable, SAMPLE_CAPACITY, SketchError, SketchSnapshot,
};

use crate::common::{readings, snapshot_of, stream};

fn merged(snaps: &[SketchSnapshot]) -> Mergeable {
    let mut out = Mergeable::empty();
    for snap in snaps {
        out.merge(&Mergeable::from_snapshot(snap).expect("decodes"))
            .expect("one shape");
    }
    out
}

fn split(stream: &[watershed_station::sketches::Reading], parts: usize) -> Vec<SketchSnapshot> {
    (0..parts)
        .map(|p| {
            let part: Vec<_> = stream
                .iter()
                .enumerate()
                .filter(|(i, _)| i % parts == p)
                .map(|(_, r)| r.clone())
                .collect();
            snapshot_of("cedar", &part)
        })
        .collect()
}

#[test]
fn six_stations_merge_to_the_sketch_of_the_whole_stream() {
    let all = readings("whole", 2_400);
    let snaps = split(&all, 6);
    assert_eq!(merged(&snaps), Mergeable::of_readings(&all));
}

#[test]
fn a_merge_with_an_empty_station_changes_nothing() {
    let all = readings("some", 50);
    let snaps = vec![snapshot_of("alder", &all), snapshot_of("birch", &[])];
    assert_eq!(merged(&snaps), Mergeable::of_readings(&all));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Merge equality for every partition of a generated stream.
    #[test]
    fn a_merged_sketch_equals_the_sketch_of_the_merged_stream(
        stream in stream(800),
        parts in 1usize..=6,
    ) {
        let snaps = split(&stream, parts);
        prop_assert_eq!(merged(&snaps), Mergeable::of_readings(&stream));
    }

    /// Space-Saving has no merge; the combined table still bounds every
    /// exact count across the stations.
    #[test]
    fn combined_hitters_bound_the_exact_total(stream in stream(800), parts in 1usize..=6) {
        let snaps = split(&stream, parts);
        let tables: Vec<HitterTable> = snaps.iter().map(|s| s.hitters.clone()).collect();
        let mut exact: BTreeMap<u32, u64> = BTreeMap::new();
        for r in &stream {
            *exact.entry(r.discharge_lps).or_default() += 1;
        }
        for row in combine_hitters(&tables) {
            let truth = exact.get(&row.discharge_lps).copied().unwrap_or(0);
            prop_assert!(row.lower <= truth && truth <= row.upper, "{:?} vs {}", row, truth);
        }
    }
}

#[test]
fn a_key_missing_from_a_full_table_adds_its_smallest_count() {
    let full = HitterTable {
        capacity: 2,
        total: 10,
        rows: vec![
            HitterRow {
                discharge_lps: 1,
                count: 6,
                error: 0,
            },
            HitterRow {
                discharge_lps: 2,
                count: 4,
                error: 1,
            },
        ],
    };
    let partial = HitterTable {
        capacity: 3,
        total: 4,
        rows: vec![
            HitterRow {
                discharge_lps: 2,
                count: 3,
                error: 0,
            },
            HitterRow {
                discharge_lps: 3,
                count: 1,
                error: 0,
            },
        ],
    };
    let rows = combine_hitters(&[full, partial]);
    let one = rows.iter().find(|r| r.discharge_lps == 1).expect("key 1");
    // Absent from the partial table: it was never seen there.
    assert_eq!((one.lower, one.upper), (6, 6));
    let two = rows.iter().find(|r| r.discharge_lps == 2).expect("key 2");
    assert_eq!((two.lower, two.upper), (3 + 3, 4 + 3));
    // Absent from the full table: at most its smallest count, 4.
    let three = rows.iter().find(|r| r.discharge_lps == 3).expect("key 3");
    assert_eq!((three.lower, three.upper), (1, 4 + 1));
    assert!(combine_hitters(&[]).is_empty());
}

#[test]
fn a_tampered_sketch_is_refused() {
    let mut snap = snapshot_of("dunlin", &readings("t", 10));
    snap.distinct = "zz".into();
    assert!(matches!(
        Mergeable::from_snapshot(&snap),
        Err(SketchError::Decode { .. })
    ));
    let mut snap = snapshot_of("dunlin", &readings("t", 10));
    snap.bloom.truncate(10);
    assert!(Mergeable::from_snapshot(&snap).is_err());
}

#[test]
fn sketches_of_another_shape_do_not_merge() {
    let mut ours = Mergeable::empty();
    let mut theirs = Mergeable::empty();
    theirs.distinct = HyperLogLog::new(ours.distinct.precision() + 1);
    assert!(matches!(
        ours.merge(&theirs),
        Err(SketchError::Shape { .. })
    ));
    assert_eq!(ours, Mergeable::empty(), "a refused merge changes nothing");
}

/// Finding (design flag 1): a reservoir merge is random. The merged sample
/// is not the sample of the merged stream, and two merges of the same pair
/// give two samples.
#[test]
fn finding_a_reservoir_merge_is_random() {
    let left: Vec<u32> = (0..500).collect();
    let right: Vec<u32> = (500..1_000).collect();
    let sample = |seed: u64, items: &[u32]| {
        let mut r = Reservoir::with_seed(SAMPLE_CAPACITY, seed);
        for &i in items {
            r.offer(i);
        }
        r
    };
    let whole: Vec<u32> = left.iter().chain(&right).copied().collect();
    let of_whole = sample(1, &whole);
    let mut samples = Vec::new();
    for seed in 1..=4 {
        let mut merged = sample(seed, &left);
        merged
            .merge(&sample(seed + 100, &right))
            .expect("same capacity");
        assert_eq!(merged.seen(), 1_000);
        assert_eq!(merged.len(), SAMPLE_CAPACITY);
        let mut items = merged.into_vec();
        items.sort_unstable();
        samples.push(items);
    }
    let mut whole_items = of_whole.into_vec();
    whole_items.sort_unstable();
    assert!(samples.iter().all(|s| *s != whole_items));
    assert!(samples.windows(2).any(|w| w[0] != w[1]));
}

/// Finding (design flag 2): a served sample cannot be rebuilt. `seen` has
/// no setter, so a reservoir rebuilt from the items counts only them, and a
/// merge then weighs the station by its sample, not by its stream.
#[test]
fn finding_a_rebuilt_reservoir_loses_what_it_saw() {
    let snap = snapshot_of("elm", &readings("seen", 1_000));
    let mut rebuilt = Reservoir::with_seed(SAMPLE_CAPACITY, 9);
    for item in &snap.sample.items {
        rebuilt.offer(item.clone());
    }
    assert_eq!(snap.sample.seen, 1_000);
    assert_eq!(
        rebuilt.seen(),
        u64::try_from(SAMPLE_CAPACITY).expect("small")
    );
}
