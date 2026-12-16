//! The station's own state: rain, inflow from upstream, and readings.
//!
//! This module has no I/O. The handlers in [`crate::api`] call it.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};

use basin::flow::FlowRule;
use basin::ids::StationSlug;

use crate::api::Level;

/// What this process does in the basin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// A gauging station with a name.
    Station {
        /// The station's name.
        slug: StationSlug,
    },
    /// A spare process that waits to take over a station.
    Standby,
    /// A process that no member lists. It tries to join and is refused.
    Stranger,
}

impl Role {
    /// The station name, if this process is a station.
    #[must_use]
    pub const fn slug(&self) -> Option<&StationSlug> {
        match self {
            Self::Station { slug } => Some(slug),
            Self::Standby | Self::Stranger => None,
        }
    }

    /// A short word for logs and the console.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Station { .. } => "station",
            Self::Standby => "standby",
            Self::Stranger => "stranger",
        }
    }
}

/// What one reading changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The rain on this station, in millimetres.
    Rain {
        /// Rain, in millimetres.
        mm: u32,
    },
    /// The discharge that one upstream station reports.
    Inflow {
        /// The upstream station.
        from: StationSlug,
        /// Its discharge, in litres per second.
        discharge_lps: u32,
    },
}

#[derive(Debug, Clone, Default)]
struct Inner {
    rain_mm: u32,
    inflows: BTreeMap<StationSlug, u32>,
    readings: u64,
    at_ms: u64,
}

impl Inner {
    /// Apply one reading.
    fn take(&mut self, change: &Change, at_ms: u64) {
        match change {
            Change::Rain { mm } => self.rain_mm = *mm,
            Change::Inflow {
                from,
                discharge_lps,
            } => {
                self.inflows.insert(from.clone(), *discharge_lps);
            }
        }
        self.at_ms = at_ms;
        self.readings = self.readings.saturating_add(1);
    }
}

/// The state of one station process.
#[derive(Debug)]
pub struct StationCore {
    role: Role,
    rule: FlowRule,
    inner: Mutex<Inner>,
    /// Held by [`StationCore::record`] from the change to the commit.
    turn: tokio::sync::Mutex<()>,
}

impl StationCore {
    /// A station with the default flow rule and no water.
    #[must_use]
    pub fn new(role: Role) -> Self {
        Self {
            role,
            rule: FlowRule::default(),
            inner: Mutex::new(Inner::default()),
            turn: tokio::sync::Mutex::new(()),
        }
    }

    /// What this process does.
    #[must_use]
    pub const fn role(&self) -> &Role {
        &self.role
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while the lock is held cannot leave `Inner` invalid:
        // every write is one assignment.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn level_of(&self, inner: &Inner) -> Option<Level> {
        let slug = self.role.slug()?;
        let inflow: Vec<u32> = inner.inflows.values().copied().collect();
        let discharge_lps = self.rule.discharge(&inflow, inner.rain_mm);
        Some(Level {
            station: slug.clone(),
            stage_cm: self.rule.stage_cm(discharge_lps),
            discharge_lps,
            at_ms: inner.at_ms,
        })
    }

    /// The current level. `None` if this process is not a station.
    #[must_use]
    pub fn level(&self) -> Option<Level> {
        let inner = self.lock();
        self.level_of(&inner)
    }

    /// Set the rain on this station and count one reading. Nothing keeps
    /// it: a handler uses [`Self::record`].
    ///
    /// Returns the new level. `None` if this process is not a station.
    pub fn rain(&self, mm: u32, at_ms: u64) -> Option<Level> {
        self.apply(&Change::Rain { mm }, at_ms)
    }

    /// Set the discharge that an upstream station reports, and count one
    /// reading. Nothing keeps it: a handler uses [`Self::record`].
    ///
    /// Returns the new level. `None` if this process is not a station.
    pub fn inflow(&self, from: StationSlug, discharge_lps: u32, at_ms: u64) -> Option<Level> {
        self.apply(
            &Change::Inflow {
                from,
                discharge_lps,
            },
            at_ms,
        )
    }

    /// Apply one reading now, with no commit.
    fn apply(&self, change: &Change, at_ms: u64) -> Option<Level> {
        self.role.slug()?;
        let mut inner = self.lock();
        inner.take(change, at_ms);
        let level = self.level_of(&inner);
        drop(inner);
        level
    }

    /// Take one reading: keep it first, then show it.
    ///
    /// `keep` gets the level that the change makes, before the station
    /// shows it. If `keep` fails, the station does not change. Readings
    /// take turns, so the store keeps levels in the order that the station
    /// shows them. Returns `Ok(None)`, and calls nothing, if this process
    /// is not a station.
    ///
    /// # Errors
    ///
    /// The error of `keep`.
    pub async fn record<F, Fut, E>(
        &self,
        change: Change,
        at_ms: u64,
        keep: F,
    ) -> Result<Option<Level>, E>
    where
        F: FnOnce(Level) -> Fut,
        Fut: Future<Output = Result<(), E>>,
    {
        let _turn = self.turn.lock().await;
        let next = {
            let mut next = self.lock().clone();
            next.take(&change, at_ms);
            next
        };
        let Some(level) = self.level_of(&next) else {
            return Ok(None);
        };
        keep(level.clone()).await?;
        self.lock().take(&change, at_ms);
        Ok(Some(level))
    }

    /// Take up the count and the time of readings that a restore brought
    /// back. Rain and inflow start again at zero.
    pub fn resume(&self, readings: u64, at_ms: u64) {
        let mut inner = self.lock();
        inner.readings = inner.readings.max(readings);
        inner.at_ms = inner.at_ms.max(at_ms);
    }

    /// How many readings this process committed.
    #[must_use]
    pub fn readings(&self) -> u64 {
        self.lock().readings
    }
}
