//! Tests for the coverage-matrix parser.
use basin::matrix::{MatrixError, Proof, parse};
use std::fmt::Write as _;

use proptest::prelude::*;

const GOOD: &str = "# Pitch

## Coverage

| # | Area | Entry | Act | Check |
|---|------|-------|-----|-------|
| 1 | iroh | serve_app serves the app | 2 | check: `basin_iroh_serve_app` |
| 2 | cli | slo replay | 6 | waiver: needs a week of logs |

## Other

| a | b |
|---|---|
| x | y |
";

#[test]
fn parses_checks_and_waivers() {
    let m = parse(GOOD).expect("parse");
    assert_eq!(m.entries().len(), 2);
    let e = &m.entries()[0];
    assert_eq!(e.number, 1);
    assert_eq!(e.area, "iroh");
    assert_eq!(e.act, "2");
    assert_eq!(e.proof, Proof::Check("basin_iroh_serve_app".into()));
    assert_eq!(
        m.entries()[1].proof,
        Proof::Waiver("needs a week of logs".into())
    );
    assert_eq!(m.checks().collect::<Vec<_>>(), ["basin_iroh_serve_app"]);
    assert_eq!(m.waivers().count(), 1);
    assert!(m.validate(2).is_ok());
    assert_eq!(
        m.validate(3),
        Err(MatrixError::Count {
            expected: 3,
            found: 2
        })
    );
}

#[test]
fn refuses_bad_tables() {
    assert_eq!(parse("# no table"), Err(MatrixError::NoSection));
    let gap = GOOD.replace("| 2 | cli", "| 3 | cli");
    assert_eq!(
        parse(&gap),
        Err(MatrixError::Numbering {
            expected: 2,
            found: 3
        })
    );
    let empty = GOOD.replace("check: `basin_iroh_serve_app`", "");
    assert_eq!(parse(&empty), Err(MatrixError::NoProof(1)));
    let bad = GOOD.replace("check: `basin_iroh_serve_app`", "maybe later");
    assert_eq!(parse(&bad), Err(MatrixError::NoProof(1)));
    let blank_waiver = GOOD.replace("waiver: needs a week of logs", "waiver:");
    assert_eq!(parse(&blank_waiver), Err(MatrixError::NoProof(2)));
    let short = GOOD.replace("| 2 | cli | slo replay | 6 |", "| 2 | cli |");
    assert_eq!(parse(&short), Err(MatrixError::Columns(2)));
    let nan = GOOD.replace("| 2 | cli", "| two | cli");
    assert!(matches!(parse(&nan), Err(MatrixError::Number(_))));
}

proptest! {
    /// Any well-formed table of n rows parses to n entries in order.
    #[test]
    fn round_trip(n in 1usize..80, waive in proptest::collection::vec(any::<bool>(), 80)) {
        let mut md = String::from("## Coverage\n\n| # | Area | Entry | Act | Check |\n|---|---|---|---|---|\n");
        for i in 1..=n {
            let proof = if waive[i - 1] { format!("waiver: reason {i}") } else { format!("check: `c{i}`") };
            writeln!(md, "| {i} | a{i} | e{i} | 1 | {proof} |").expect("write");
        }
        let m = parse(&md).expect("parse");
        prop_assert_eq!(m.entries().len(), n);
        prop_assert!(m.validate(n).is_ok());
        prop_assert_eq!(m.checks().count() + m.waivers().count(), n);
    }

    /// The parser never panics on any input.
    #[test]
    fn never_panics(s in ".{0,400}") {
        let _ = parse(&s);
        let _ = parse(&format!("## Coverage\n\n| # | a |\n|---|---|\n{s}"));
    }
}

/// The repository's own `PITCH.md` covers all 62 entries, each with a
/// drill check name of the form `stage.name`.
#[test]
fn the_pitch_covers_all_62_entries() {
    let md = include_str!("../../../PITCH.md");
    let matrix = parse(md).expect("PITCH.md parses");
    matrix.validate(62).expect("62 rows");
    let names: Vec<&str> = matrix.checks().collect();
    assert_eq!(names.len(), 62, "every row names a check");
    for name in names {
        let (stage, check) = name.split_once('.').expect("stage.name");
        let ok = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        };
        assert!(ok(stage) && ok(check), "bad check name {name}");
    }
}
