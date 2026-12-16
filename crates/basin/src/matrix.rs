//! The coverage-matrix parser. It reads the table in `PITCH.md`.
//!
//! The table is under a `## Coverage` heading. It has five columns:
//! `# | Area | Entry | Act | Check`. The check cell is `check: <name>` or
//! `waiver: <reason>`. A name can be in backticks.

/// How an entry is shown to hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proof {
    /// The name of an automated check.
    Check(String),
    /// A written reason why there is no automated check.
    Waiver(String),
}

/// One changelog entry in the matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The row number, from 1.
    pub number: u16,
    /// The changelog area.
    pub area: String,
    /// A short summary of the entry.
    pub summary: String,
    /// The act that shows the entry, or `ride-along`.
    pub act: String,
    /// The check or the waiver.
    pub proof: Proof,
}

/// The parsed coverage table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matrix {
    entries: Vec<Entry>,
}

/// Why the table is not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MatrixError {
    /// There is no `## Coverage` section with a table.
    #[error("no '## Coverage' section with a table")]
    NoSection,
    /// The rows are not numbered 1, 2, 3 and so on.
    #[error("row number {found} where {expected} was expected")]
    Numbering {
        /// The number that should come next.
        expected: u16,
        /// The number found.
        found: u16,
    },
    /// A row has no check and no waiver.
    #[error("row {0} has no 'check:' and no 'waiver:'")]
    NoProof(u16),
    /// A row does not have five columns.
    #[error("row {0} does not have five columns")]
    Columns(u16),
    /// The first cell is not a number.
    #[error("row number {0:?} is not a number")]
    Number(String),
    /// The table does not have the expected number of rows.
    #[error("{found} rows where {expected} were expected")]
    Count {
        /// Rows expected.
        expected: usize,
        /// Rows found.
        found: usize,
    },
}

/// Parse the coverage table out of a Markdown document.
///
/// # Errors
///
/// Returns a [`MatrixError`] when the section or a row is not valid.
pub fn parse(md: &str) -> Result<Matrix, MatrixError> {
    let mut lines = md
        .lines()
        .skip_while(|l| l.trim() != "## Coverage")
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .map(str::trim)
        .filter(|l| l.starts_with('|'));
    // The first two table lines are the header and the rule.
    if lines.next().is_none() || lines.next().is_none() {
        return Err(MatrixError::NoSection);
    }
    let mut entries = Vec::new();
    let mut expected: u16 = 1;
    for line in lines {
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        let raw = cells.first().copied().unwrap_or_default();
        let number: u16 = raw
            .parse()
            .map_err(|_| MatrixError::Number(raw.to_owned()))?;
        if number != expected {
            return Err(MatrixError::Numbering {
                expected,
                found: number,
            });
        }
        let [_, area, summary, act, check] = cells[..] else {
            return Err(MatrixError::Columns(number));
        };
        let proof = parse_proof(check).ok_or(MatrixError::NoProof(number))?;
        entries.push(Entry {
            number,
            area: area.to_owned(),
            summary: summary.to_owned(),
            act: act.to_owned(),
            proof,
        });
        expected = expected.saturating_add(1);
    }
    Ok(Matrix { entries })
}

fn parse_proof(cell: &str) -> Option<Proof> {
    let clean = |s: &str| s.trim().trim_matches('`').trim().to_owned();
    if let Some(rest) = cell.strip_prefix("check:") {
        let name = clean(rest);
        return (!name.is_empty()).then_some(Proof::Check(name));
    }
    if let Some(rest) = cell.strip_prefix("waiver:") {
        let reason = rest.trim().to_owned();
        return (!reason.is_empty()).then_some(Proof::Waiver(reason));
    }
    None
}

impl Matrix {
    /// All rows in order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The names of all checks.
    pub fn checks(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter_map(|e| match &e.proof {
            Proof::Check(c) => Some(c.as_str()),
            Proof::Waiver(_) => None,
        })
    }

    /// The reasons of all waivers.
    pub fn waivers(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter_map(|e| match &e.proof {
            Proof::Waiver(w) => Some(w.as_str()),
            Proof::Check(_) => None,
        })
    }

    /// Check that the table has `expected` rows.
    ///
    /// # Errors
    ///
    /// Returns [`MatrixError::Count`] when the count differs.
    pub const fn validate(&self, expected: usize) -> Result<(), MatrixError> {
        if self.entries.len() == expected {
            Ok(())
        } else {
            Err(MatrixError::Count {
                expected,
                found: self.entries.len(),
            })
        }
    }
}
