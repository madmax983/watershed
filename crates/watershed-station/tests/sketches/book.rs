//! The station's book of sketches: what it accepts, refuses and flags.

use watershed_station::sketches::{
    MAX_BATCH, MAX_NOTE_LEN, MAX_READING_ID_LEN, MAX_RECORD, MAX_STAGE_CM, MIN_STAGE_CM, Mergeable,
    ReadingError, ReadingId, SAMPLE_CAPACITY, STAGE_OFFSET_CM, SketchBook,
};

use crate::common::{book_of, id, reading, readings, slug};

#[test]
fn a_new_batch_is_accepted_and_recorded() {
    let book = SketchBook::with_sample_seed(1);
    let receipt = book.record(&readings("a", 10)).expect("valid");
    assert_eq!(receipt.accepted, 10);
    assert!(receipt.replayed.is_empty());
    assert_eq!(book.len(), 10);
    let snap = book.snapshot(slug("alder"));
    assert_eq!(snap.station, slug("alder"));
    assert_eq!(snap.readings.len(), 10);
    assert_eq!(snap.replays, 0);
}

#[test]
fn a_replayed_batch_is_flagged_and_not_recorded_twice() {
    let batch = readings("logger-3", 50);
    let book = book_of(&batch);
    let before = book.snapshot(slug("birch"));
    let receipt = book.record(&batch).expect("valid");
    assert_eq!(receipt.accepted, 0);
    let ids: Vec<ReadingId> = batch.iter().map(|r| r.id.clone()).collect();
    assert_eq!(receipt.replayed, ids);
    let after = book.snapshot(slug("birch"));
    assert_eq!(after.readings, before.readings);
    assert_eq!(after.replays, 50);
    // A replay changes no sketch: the sketches still equal the sketch of the
    // record.
    assert_eq!(
        Mergeable::from_snapshot(&after).expect("decodes"),
        Mergeable::of_readings(&after.readings)
    );
}

#[test]
fn a_duplicate_inside_one_batch_is_flagged() {
    let book = SketchBook::with_sample_seed(1);
    let batch = vec![
        reading("x-1", 10, 5),
        reading("x-1", 10, 5),
        reading("x-2", 1, 1),
    ];
    let receipt = book.record(&batch).expect("valid");
    assert_eq!(receipt.accepted, 2);
    assert_eq!(receipt.replayed, vec![id("x-1")]);
    assert_eq!(book.len(), 2);
}

#[test]
fn an_empty_batch_records_nothing() {
    let book = SketchBook::with_sample_seed(1);
    let receipt = book.record(&[]).expect("valid");
    assert_eq!(receipt.accepted, 0);
    assert!(book.is_empty());
}

#[test]
fn a_stage_at_the_low_limit_is_kept_and_one_below_is_refused() {
    assert_eq!(MIN_STAGE_CM, -STAGE_OFFSET_CM);
    let book = SketchBook::with_sample_seed(1);
    book.record(&[
        reading("low", MIN_STAGE_CM, 0),
        reading("high", MAX_STAGE_CM, 0),
    ])
    .expect("both limits are valid");
    let snap = book.snapshot(slug("cedar"));
    // The stage sketch kept both: the offset makes the lowest stage zero.
    assert_eq!(
        Mergeable::from_snapshot(&snap)
            .expect("decodes")
            .stage
            .count(),
        2
    );

    let err = book
        .record(&[reading("ok", 0, 0), reading("below", MIN_STAGE_CM - 1, 0)])
        .expect_err("below the low limit");
    assert!(matches!(err, ReadingError::Stage { .. }), "{err}");
    let err = book
        .record(&[reading("above", MAX_STAGE_CM + 1, 0)])
        .expect_err("above the high limit");
    assert!(matches!(err, ReadingError::Stage { .. }), "{err}");
    // A refused batch changes nothing, not even its valid readings.
    assert_eq!(book.len(), 2);
}

#[test]
fn a_batch_past_the_batch_limit_is_refused() {
    let book = SketchBook::with_sample_seed(1);
    let max = u32::try_from(MAX_BATCH).expect("small");
    book.record(&readings("full", max))
        .expect("the limit itself is valid");
    let err = book
        .record(&readings("over", max + 1))
        .expect_err("one past the limit");
    assert!(matches!(err, ReadingError::BatchTooLarge { .. }), "{err}");
}

#[test]
fn the_record_refuses_a_batch_past_its_capacity() {
    let book = SketchBook::with_sample_seed(1);
    let max = u32::try_from(MAX_BATCH).expect("small");
    let mut held = 0;
    let mut n = 0;
    while held + MAX_BATCH <= MAX_RECORD {
        book.record(&readings(&format!("b{n}"), max))
            .expect("room left");
        held += MAX_BATCH;
        n += 1;
    }
    let room = u32::try_from(MAX_RECORD - held).expect("small");
    if room > 0 {
        book.record(&readings("last", room)).expect("exactly full");
    }
    assert_eq!(book.len(), MAX_RECORD);
    let err = book.record(&readings("more", 1)).expect_err("full");
    assert!(matches!(err, ReadingError::RecordFull { .. }), "{err}");
    // A replay of held readings is still flagged when the record is full.
    let receipt = book
        .record(&readings("b0", 3))
        .expect("a pure replay adds nothing");
    assert_eq!(receipt.replayed.len(), 3);
}

#[test]
fn reading_ids_follow_their_rules() {
    assert!(ReadingId::new("logger-3/batch-7/12").is_ok());
    assert!(ReadingId::new("").is_err());
    assert!(ReadingId::new("a".repeat(MAX_READING_ID_LEN)).is_ok());
    assert!(ReadingId::new("a".repeat(MAX_READING_ID_LEN + 1)).is_err());
    assert!(ReadingId::new("bad\nid").is_err());
    let parsed: Result<ReadingId, _> = serde_json::from_str("\"\"");
    assert!(parsed.is_err(), "serde applies the same rules");
}

#[test]
fn a_note_past_the_length_limit_is_refused() {
    let book = SketchBook::with_sample_seed(1);
    let ok = reading("n-1", 0, 0).with_note("a".repeat(MAX_NOTE_LEN));
    book.record(&[ok]).expect("the limit itself is valid");
    let long = reading("n-2", 0, 0).with_note("a".repeat(MAX_NOTE_LEN + 1));
    let err = book.record(&[long]).expect_err("too long");
    assert!(matches!(err, ReadingError::Note { .. }), "{err}");
}

#[test]
fn notes_are_sketched_one_by_one_and_in_the_union() {
    let book = SketchBook::with_sample_seed(1);
    book.record(&[
        reading("n-1", 0, 0).with_note("the river rose two metres at the gauge"),
        reading("n-2", 0, 0),
        reading("n-3", 0, 0).with_note("ice on the weir"),
    ])
    .expect("valid");
    let snap = book.snapshot(slug("dunlin"));
    let ids: Vec<&str> = snap.notes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["n-1", "n-3"]);
    assert!(
        !Mergeable::from_snapshot(&snap)
            .expect("decodes")
            .notes
            .is_empty()
    );
}

#[test]
fn live_levels_get_their_own_ids() {
    let book = SketchBook::with_sample_seed(1);
    let first = book.record_live(&slug("elm"), 120, 40).expect("recorded");
    let second = book.record_live(&slug("elm"), 121, 41).expect("recorded");
    assert_ne!(first, second);
    assert!(first.as_str().starts_with("elm/live/"));
    assert_eq!(book.len(), 2);
}

#[test]
fn a_live_stage_past_the_high_limit_is_not_recorded() {
    let book = SketchBook::with_sample_seed(1);
    let over = u32::try_from(MAX_STAGE_CM).expect("positive") + 1;
    assert!(book.record_live(&slug("elm"), over, 1).is_none());
    assert!(book.is_empty());
}

#[test]
fn the_sample_holds_min_of_seen_and_capacity_and_only_offered_items() {
    for n in [
        0,
        1,
        SAMPLE_CAPACITY - 1,
        SAMPLE_CAPACITY,
        SAMPLE_CAPACITY + 1,
        500,
    ] {
        let batch = readings("s", u32::try_from(n).expect("small"));
        let snap = book_of(&batch).snapshot(slug("fen"));
        assert_eq!(snap.sample.seen, u64::try_from(n).expect("small"));
        assert_eq!(snap.sample.items.len(), n.min(SAMPLE_CAPACITY));
        assert!(
            snap.sample
                .items
                .iter()
                .all(|i| batch.iter().any(|r| &r.id == i))
        );
    }
}
