//! Act 5 at the confluence: R8 and entry 52.
//!
//! The pure tests build real station books in process. The last test
//! starts the real basin; nothing is mocked, and every wait polls with a
//! deadline.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::time::Duration;

use basin::ids::StationSlug;
use proptest::prelude::*;
use serde_json::{Value, json};
use watershed_confluence::river_sketches::{RiverReport, river_report};
use watershed_station::sketches::{Reading, ReadingId, SketchBook, SketchSnapshot};

const STATIONS: [&str; 6] = ["alder", "birch", "cedar", "dunlin", "elm", "fen"];
const NOTE: &str = "the river rose two metres overnight at the gauge below the mill race";
const NEAR: &str = "the river rose two metres overnight at the old gauge below the mill race";
const OTHER: &str = "ice formed on the weir and the logger battery ran flat by noon";

fn reading(id: &str, stage_cm: i32, discharge_lps: u32) -> Reading {
    Reading::new(ReadingId::new(id).expect("id"), stage_cm, discharge_lps)
}

fn stream(prefix: &str, n: u32) -> Vec<Reading> {
    (0..n)
        .map(|i| {
            let stage = i32::try_from((i * 13) % 700).expect("small") - 200;
            reading(&format!("{prefix}-{i}"), stage, (i * 7) % 250)
        })
        .collect()
}

fn snapshot(station: &str, readings: &[Reading]) -> SketchSnapshot {
    let book = SketchBook::with_sample_seed(11);
    book.record(readings).expect("valid");
    book.snapshot(StationSlug::new(station).expect("slug"))
}

fn six(readings: &[Reading]) -> Vec<SketchSnapshot> {
    STATIONS
        .iter()
        .enumerate()
        .map(|(n, s)| {
            let part: Vec<Reading> = readings
                .iter()
                .enumerate()
                .filter(|(i, _)| i % STATIONS.len() == n)
                .map(|(_, r)| r.clone())
                .collect();
            snapshot(s, &part)
        })
        .collect()
}

fn assert_all_within(report: &RiverReport) {
    assert!(report.distinct.within, "{:?}", report.distinct);
    assert!(report.frequency.within, "{:?}", report.frequency);
    assert!(report.membership.within, "{:?}", report.membership);
    assert!(report.stage.within, "{:?}", report.stage);
    assert!(report.hitters.within, "{:?}", report.hitters);
    assert!(report.samples.within, "{:?}", report.samples);
    assert!(report.notes.within, "{:?}", report.notes);
    for (name, merged) in [
        ("distinct", report.distinct.merged_equals_stream),
        ("frequency", report.frequency.merged_equals_stream),
        ("membership", report.membership.merged_equals_stream),
        ("stage", report.stage.merged_equals_stream),
        ("notes", report.notes.merged_equals_stream),
    ] {
        assert!(
            merged,
            "{name}: the merged sketch is not the sketch of the stream"
        );
    }
    assert!(report.within);
}

#[test]
fn six_stations_merge_within_every_bound() {
    let all = stream("logger", 3_000);
    let report = river_report(&six(&all)).expect("decodes");
    assert_eq!(report.readings, 3_000);
    assert_eq!(report.stations.len(), 6);
    assert_eq!(report.distinct.exact, 250);
    assert!(!report.frequency.rows.is_empty());
    assert_eq!(report.stage.rows.len(), 3);
    assert!(report.membership.probes > 0);
    assert_all_within(&report);
}

#[test]
fn an_empty_basin_is_within_every_bound() {
    assert_all_within(&river_report(&six(&[])).expect("decodes"));
    let none = river_report(&[]).expect("no stations");
    assert_eq!(none.readings, 0);
    assert!(none.within);
}

#[test]
fn near_identical_notes_at_two_stations_pair() {
    let snaps = vec![
        snapshot("alder", &[reading("a-1", 10, 1).with_note(NOTE)]),
        snapshot("fen", &[reading("f-1", 12, 2).with_note(NEAR)]),
        snapshot("cedar", &[reading("c-1", 14, 3).with_note(OTHER)]),
    ];
    let report = river_report(&snaps).expect("decodes");
    assert_eq!(report.notes.notes, 3);
    let pair = |a: &str, b: &str| {
        report
            .notes
            .pairs
            .iter()
            .find(|p| (p.a == a && p.b == b) || (p.a == b && p.b == a))
            .cloned()
    };
    let near = pair("alder/a-1", "fen/f-1").expect("the near pair is listed");
    assert!(near.near_duplicate && near.within, "{near:?}");
    assert!(near.exact > 0.5, "{near:?}");
    assert!(pair("alder/a-1", "cedar/c-1").is_none_or(|p| !p.near_duplicate));
    assert_all_within(&report);
}

#[test]
fn replays_show_per_station() {
    let batch = stream("dup", 20);
    let book = SketchBook::with_sample_seed(3);
    book.record(&batch).expect("valid");
    book.record(&batch).expect("valid");
    let snaps = vec![book.snapshot(StationSlug::new("birch").expect("slug"))];
    let report = river_report(&snaps).expect("decodes");
    assert_eq!(report.stations[0].replays, 20);
    assert_eq!(report.readings, 20);
    assert_all_within(&report);
}

#[test]
fn a_station_whose_stage_answers_differ_is_caught() {
    let mut snaps = six(&stream("lie", 600));
    if let Some(row) = snaps[2].stage.first_mut() {
        row.value = row.value.map(|v| v * 2.0);
    }
    let report = river_report(&snaps).expect("decodes");
    assert!(!report.stage.stations_agree);
    assert!(!report.stations[2].stage_agrees);
    assert!(!report.within);
}

#[test]
fn a_sample_item_that_was_never_offered_is_caught() {
    let mut snaps = six(&stream("fake", 600));
    snaps[0].sample.items[0] = ReadingId::new("never-offered").expect("id");
    let report = river_report(&snaps).expect("decodes");
    assert!(!report.samples.within);
    assert!(!report.within);
}

#[test]
fn a_tampered_snapshot_is_an_error() {
    let mut snaps = six(&stream("bad", 60));
    snaps[1].frequency = "not hex".into();
    assert!(river_report(&snaps).is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// R8 and entry 52 over generated streams split across the six stations.
    #[test]
    fn generated_streams_merge_within_every_bound(
        values in prop::collection::vec((-1_000i32..=9_000, 0u32..2_000), 0..1_200),
    ) {
        let readings: Vec<Reading> = values
            .iter()
            .enumerate()
            .map(|(i, (s, d))| reading(&format!("g-{i}"), *s, *d))
            .collect();
        assert_all_within(&river_report(&six(&readings)).expect("decodes"));
    }
}

fn batch(prefix: &str, n: u32, note: Option<&str>) -> Value {
    let mut readings: Vec<Value> = stream(prefix, n)
        .into_iter()
        .map(|r| json!({ "id": r.id, "stage_cm": r.stage_cm, "discharge_lps": r.discharge_lps }))
        .collect();
    if let (Some(text), Some(first)) = (note, readings.first_mut()) {
        first["note"] = json!(text);
    }
    json!({ "readings": readings })
}

#[test]
fn act_five_on_the_running_basin() {
    let basin = common::Basin::start();
    let flowing = |b: &common::Basin| {
        let r = b.report();
        STATIONS
            .iter()
            .all(|s| r["stations"][s]["state"].as_str() == Some("flowing"))
    };
    basin.wait_for("six flowing stations", Duration::from_mins(2), flowing);

    // Rain on the basin: each committed level goes into the sketches.
    for _ in 0..3 {
        assert_eq!(basin.post("/console/rain", None).0, 200);
    }

    // Logger batches through the console, one per station.
    for (i, s) in STATIONS.iter().enumerate() {
        let note = match *s {
            "alder" => Some(NOTE),
            "fen" => Some(NEAR),
            "cedar" => Some(OTHER),
            _ => None,
        };
        let mut body = batch(
            &format!("{s}-logger"),
            200 + u32::try_from(i).expect("small"),
            note,
        );
        body["station"] = json!(s);
        let (status, text) = basin.post("/api/sketches/readings", Some(&body.to_string()));
        assert_eq!(status, 200, "{text}");
        let receipt: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(
            receipt["replayed"].as_array().map(Vec::len),
            Some(0),
            "{text}"
        );
    }

    // The failure: a replayed batch. The Bloom filter flags every reading.
    let mut replay = batch("birch-logger", 201, None);
    replay["station"] = json!("birch");
    let (status, text) = basin.post("/api/sketches/readings", Some(&replay.to_string()));
    assert_eq!(status, 200, "{text}");
    let receipt: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(receipt["accepted"], 0, "{text}");
    assert_eq!(receipt["replayed"].as_array().map(Vec::len), Some(201));

    // An unknown station is a 404.
    let unknown = json!({ "station": "nowhere", "readings": [] }).to_string();
    assert_eq!(basin.post("/api/sketches/readings", Some(&unknown)).0, 404);

    // The merged report: every answer within its bound; the rain arrived.
    let logged: u64 = (200..206).sum();
    let report = |b: &common::Basin| -> Value {
        let (status, text) = b.get("/api/sketches");
        assert_eq!(status, 200, "{text}");
        serde_json::from_str(&text).expect("json")
    };
    basin.wait_for("the rain in the sketches", Duration::from_mins(1), |b| {
        report(b)["readings"].as_u64().unwrap_or(0) > logged
    });
    let r = report(&basin);
    assert_eq!(r["missing"].as_array().map(Vec::len), Some(0), "{r}");
    assert_eq!(r["within"], true, "{r}");
    for sketch in ["distinct", "frequency", "membership", "stage", "notes"] {
        assert_eq!(r[sketch]["merged_equals_stream"], true, "{sketch}: {r}");
    }
    let birch = r["stations"]
        .as_array()
        .and_then(|s| s.iter().find(|x| x["station"] == "birch"))
        .expect("birch");
    assert_eq!(birch["replays"], 201);
    let pairs = r["notes"]["pairs"].as_array().expect("pairs");
    assert!(pairs.iter().any(|p| p["near_duplicate"] == true
        && [p["a"].as_str(), p["b"].as_str()].contains(&Some("alder/alder-logger-0"))
        && [p["a"].as_str(), p["b"].as_str()].contains(&Some("fen/fen-logger-0"))));

    // The console panel shows each answer beside the exact one.
    let (status, page) = basin.get("/console/sketches");
    assert_eq!(status, 200);
    assert!(
        page.contains("HyperLogLog") && page.contains("exact"),
        "{page}"
    );
}
