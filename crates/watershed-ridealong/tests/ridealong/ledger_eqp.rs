//! Entry 10: the Ledger EQP gate, built in Watershed.
//!
//! Autumn's ledger capture records no plan for an app's own statements
//! (its call sites resolve only under the registry), and the full-scan
//! and sort findings live in Autumn's repo scripts. So this test runs
//! `EXPLAIN QUERY PLAN` on each statement of the gauge ledger and fails on
//! `SCAN <table>`, `USE TEMP B-TREE` or an automatic index.

use autumn_web::reexports::diesel::{Connection as _, SqliteConnection};
use watershed_ridealong::ledger::{
    self, GAUGE_LEDGER_SCHEMA, GAUGE_LEDGER_STATEMENTS, LedgerError, PlanFinding,
};

fn ledger_db() -> SqliteConnection {
    let mut conn = SqliteConnection::establish(":memory:").expect("sqlite");
    ledger::create_schema(&mut conn).expect("schema");
    conn
}

#[test]
fn every_statement_of_the_gauge_ledger_passes_the_gate() {
    let mut conn = ledger_db();
    assert!(!GAUGE_LEDGER_STATEMENTS.is_empty());
    for statement in GAUGE_LEDGER_STATEMENTS {
        let plan = ledger::explain(&mut conn, statement.sql).expect("plan");
        assert!(!plan.is_empty(), "{}: empty plan", statement.name);
        let findings = ledger::findings(&plan);
        assert!(
            findings.is_empty(),
            "{}: {findings:?}\n{plan:?}",
            statement.name
        );
    }
    assert!(
        ledger::gate(&mut conn, GAUGE_LEDGER_STATEMENTS)
            .expect("gate")
            .is_empty()
    );
}

#[test]
fn a_seeded_query_on_an_unindexed_column_fails_with_a_full_scan() {
    let mut conn = ledger_db();
    let plan = ledger::explain(&mut conn, "SELECT id FROM readings WHERE discharge_lps > ?")
        .expect("plan");
    assert_eq!(
        ledger::findings(&plan),
        vec![PlanFinding::FullScan {
            table: "readings".to_owned()
        }],
        "{plan:?}"
    );
}

#[test]
fn a_seeded_sort_on_an_unindexed_column_fails_with_a_temp_b_tree() {
    let mut conn = ledger_db();
    let plan = ledger::explain(
        &mut conn,
        "SELECT id FROM readings WHERE station = ? ORDER BY discharge_lps",
    )
    .expect("plan");
    let findings = ledger::findings(&plan);
    assert!(
        findings
            .iter()
            .any(|f| matches!(f, PlanFinding::TempBTree { .. })),
        "{findings:?}\n{plan:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|f| matches!(f, PlanFinding::FullScan { .. })),
        "the station index serves the filter: {findings:?}"
    );
}

#[test]
fn the_gate_names_each_bad_statement() {
    let mut conn = ledger_db();
    let seeded = [
        ledger::Statement {
            name: "good",
            sql: "SELECT stage_cm FROM readings WHERE station = ? ORDER BY at_ms DESC LIMIT 1",
        },
        ledger::Statement {
            name: "bad",
            sql: "SELECT * FROM readings",
        },
    ];
    let failures = ledger::gate(&mut conn, &seeded).expect("gate");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(failures[0].0, "bad");
}

#[test]
fn a_constant_row_is_not_a_table_scan() {
    assert!(ledger::findings(&["SCAN CONSTANT ROW".to_owned()]).is_empty());
}

#[test]
fn an_automatic_index_is_a_finding() {
    let plan = ["SEARCH r USING AUTOMATIC COVERING INDEX (station=?)".to_owned()];
    assert_eq!(
        ledger::findings(&plan),
        vec![PlanFinding::AutoIndex {
            table: "r".to_owned()
        }]
    );
}

#[test]
fn a_covering_index_scan_is_still_a_full_scan() {
    let plan = ["SCAN readings USING COVERING INDEX readings_by_station".to_owned()];
    assert_eq!(
        ledger::findings(&plan),
        vec![PlanFinding::FullScan {
            table: "readings".to_owned()
        }]
    );
}

#[test]
fn a_statement_on_a_missing_table_is_an_error_not_a_pass() {
    let mut conn = ledger_db();
    let err = ledger::explain(&mut conn, "SELECT * FROM nowhere").expect_err("no table");
    assert!(matches!(err, LedgerError::Plan { .. }), "{err:?}");
}

#[test]
fn the_schema_has_the_indexes_the_gate_needs() {
    assert!(
        GAUGE_LEDGER_SCHEMA
            .iter()
            .any(|ddl| ddl.contains("CREATE INDEX readings_by_station_time"))
    );
}

#[test]
fn a_question_mark_in_quotes_is_not_a_parameter() {
    let mut conn = ledger_db();
    let plan = ledger::explain(
        &mut conn,
        "SELECT id FROM readings WHERE station = '?' AND at_ms > ?",
    )
    .expect("one parameter, not two");
    assert!(ledger::findings(&plan).is_empty(), "{plan:?}");
}
