//! The gauge ledger and its plan gate (changelog entry 10).
//!
//! Autumn's ledger capture plans a `SQLite` statement only when its call site
//! is inside the Autumn workspace, and its findings live in Autumn's repo
//! scripts. Watershed runs its own gate: `EXPLAIN QUERY PLAN` on each
//! statement the app sends, and a finding for each full scan, temporary
//! B-tree and automatic index.

use autumn_web::reexports::diesel::{
    self, QueryableByName, RunQueryDsl as _, SqliteConnection, deserialize,
    row::NamedRow,
    sql_types::{Integer, Nullable, Text},
    sqlite::Sqlite,
};

/// The schema of the gauge ledger.
pub const GAUGE_LEDGER_SCHEMA: &[&str] = &[
    "CREATE TABLE readings (\
        id INTEGER PRIMARY KEY, \
        station TEXT NOT NULL, \
        stage_cm INTEGER NOT NULL, \
        discharge_lps INTEGER NOT NULL, \
        at_ms INTEGER NOT NULL)",
    "CREATE INDEX readings_by_station_time ON readings (station, at_ms)",
];

/// One named statement of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Statement {
    /// A short name for reports.
    pub name: &'static str,
    /// The SQL text. Each `?` is a parameter.
    pub sql: &'static str,
}

/// Every read and delete statement the gauge ledger sends.
pub const GAUGE_LEDGER_STATEMENTS: &[Statement] = &[
    Statement {
        name: "latest_stage",
        sql: "SELECT stage_cm, at_ms FROM readings WHERE station = ? ORDER BY at_ms DESC LIMIT 1",
    },
    Statement {
        name: "readings_since",
        sql: "SELECT id, stage_cm, at_ms FROM readings WHERE station = ? AND at_ms > ? ORDER BY at_ms",
    },
    Statement {
        name: "reading_by_id",
        sql: "SELECT id, station, stage_cm, discharge_lps, at_ms FROM readings WHERE id = ?",
    },
    Statement {
        name: "forget_station",
        sql: "DELETE FROM readings WHERE station = ?",
    },
];

/// Why the gate cannot plan a statement.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LedgerError {
    /// `SQLite` refused the statement or the plan.
    #[error("cannot plan {sql:?}: {message}")]
    Plan {
        /// The statement.
        sql: String,
        /// The `SQLite` message.
        message: String,
    },
}

/// A plan step that the gate refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanFinding {
    /// `SCAN <table>`: the statement reads every row of the table or of an
    /// index.
    FullScan {
        /// The table or its alias.
        table: String,
    },
    /// `USE TEMP B-TREE`: the statement sorts or groups with no index.
    TempBTree {
        /// What the B-tree is for, for example `FOR ORDER BY`.
        purpose: String,
    },
    /// `SQLite` builds an automatic index for the statement.
    AutoIndex {
        /// The table or its alias.
        table: String,
    },
}

/// One row of `EXPLAIN QUERY PLAN`.
struct PlanRow {
    detail: String,
}

impl QueryableByName<Sqlite> for PlanRow {
    fn build<'a>(row: &impl NamedRow<'a, Sqlite>) -> deserialize::Result<Self> {
        let _id = NamedRow::get::<Integer, i32>(row, "id")?;
        Ok(Self {
            detail: NamedRow::get::<Text, String>(row, "detail")?,
        })
    }
}

fn plan_error(sql: &str, err: &diesel::result::Error) -> LedgerError {
    LedgerError::Plan {
        sql: sql.to_owned(),
        message: err.to_string(),
    }
}

/// Create the gauge ledger schema.
///
/// # Errors
///
/// [`LedgerError::Plan`] when `SQLite` refuses a statement.
pub fn create_schema(conn: &mut SqliteConnection) -> Result<(), LedgerError> {
    for ddl in GAUGE_LEDGER_SCHEMA {
        diesel::sql_query(*ddl)
            .execute(conn)
            .map_err(|e| plan_error(ddl, &e))?;
    }
    Ok(())
}

/// The number of `?` parameters in `sql`. Text in quotes does not count.
fn parameters(sql: &str) -> usize {
    let mut quote = None;
    let mut count = 0;
    for c in sql.chars() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '?') => count += 1,
            _ => {}
        }
    }
    count
}

/// The `EXPLAIN QUERY PLAN` details of `sql`, in plan order. Each
/// parameter is bound to `NULL`; the plan does not depend on the values.
///
/// # Errors
///
/// [`LedgerError::Plan`] when `SQLite` cannot plan the statement.
pub fn explain(conn: &mut SqliteConnection, sql: &str) -> Result<Vec<String>, LedgerError> {
    let mut query = diesel::sql_query(format!("EXPLAIN QUERY PLAN {sql}")).into_boxed();
    for _ in 0..parameters(sql) {
        query = query.bind::<Nullable<Integer>, _>(None::<i32>);
    }
    let rows: Vec<PlanRow> = query.load(conn).map_err(|e| plan_error(sql, &e))?;
    Ok(rows.into_iter().map(|r| r.detail).collect())
}

fn first_word(text: &str) -> String {
    text.split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// The findings in a plan. An empty list passes the gate.
#[must_use]
pub fn findings(plan: &[String]) -> Vec<PlanFinding> {
    let mut out = Vec::new();
    for detail in plan {
        let detail = detail.trim();
        if detail.contains("AUTOMATIC") && detail.contains("INDEX") {
            let rest = detail
                .strip_prefix("SEARCH ")
                .or_else(|| detail.strip_prefix("SCAN "))
                .unwrap_or(detail);
            out.push(PlanFinding::AutoIndex {
                table: first_word(rest),
            });
        } else if let Some(rest) = detail.strip_prefix("SCAN ") {
            let table = first_word(rest);
            if table != "CONSTANT" && !table.starts_with('(') {
                out.push(PlanFinding::FullScan { table });
            }
        }
        if let Some(at) = detail.find("USE TEMP B-TREE") {
            let purpose = detail[at + "USE TEMP B-TREE".len()..].trim().to_owned();
            out.push(PlanFinding::TempBTree { purpose });
        }
    }
    out
}

/// Run the gate on `statements`. Returns each statement that has a
/// finding, with its findings.
///
/// # Errors
///
/// [`LedgerError::Plan`] when a statement cannot be planned. An unplanned
/// statement never passes.
pub fn gate(
    conn: &mut SqliteConnection,
    statements: &[Statement],
) -> Result<Vec<(&'static str, Vec<PlanFinding>)>, LedgerError> {
    let mut failures = Vec::new();
    for statement in statements {
        let found = findings(&explain(conn, statement.sql)?);
        if !found.is_empty() {
            failures.push((statement.name, found));
        }
    }
    Ok(failures)
}
