//! Where a station keeps its readings: two fleets under one tenant.
//!
//! The tenant is the station slug. Each reading is a row in the default
//! `SQLite` fleet and a line in the hydro fleet. The row keeps the epoch of
//! the database that took it and the instant the commit returned, so the
//! station can ask the replica bound about it (entry 28, I-7).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use autumn_web::db::fleet::{DatabaseFleet, FleetDatabase, FleetError};
use autumn_web::db::fleet_replication::{Coverage as FleetCoverage, ReplicaBound};
use autumn_web::fleet_layout::FleetDbKey;
use autumn_web::lock::FencingToken;
use autumn_web::reexports::diesel_async::RunQueryDsl as _;
use autumn_web::time::{ClockSource, Timestamp};
use basin::coverage::Coverage;
use basin::ids::StationSlug;
use diesel::sql_types::{BigInt, Nullable, Text};
use thiserror::Error;

use crate::hydro::{self, HydroEngine, HydroError};
use crate::reading::{ReadingError, ReadingId, Sample};

/// The table of readings in each station database.
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS readings (\
     seq INTEGER PRIMARY KEY AUTOINCREMENT, \
     id TEXT NOT NULL UNIQUE, \
     stage_cm INTEGER NOT NULL, \
     discharge_lps INTEGER NOT NULL, \
     at_ms INTEGER NOT NULL, \
     epoch INTEGER NOT NULL, \
     committed_at_ns INTEGER)";

/// A store error.
#[derive(Debug, Error)]
pub enum StoreError {
    /// A fleet refused an open or a ship.
    #[error("fleet: {0}")]
    Fleet(#[from] FleetError),
    /// A connection or a statement failed.
    #[error("readings database: {0}")]
    Sql(String),
    /// The hydro journal failed.
    #[error(transparent)]
    Hydro(#[from] HydroError),
    /// A stored id or the boot id is not valid.
    #[error(transparent)]
    Reading(#[from] ReadingError),
    /// A stored number is out of range.
    #[error("a stored {0} is out of range")]
    Range(&'static str),
}

fn sql(e: impl std::fmt::Display) -> StoreError {
    StoreError::Sql(e.to_string())
}

/// A reading to commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewReading {
    /// Stage, in centimetres.
    pub stage_cm: u32,
    /// Discharge, in litres per second.
    pub discharge_lps: u32,
    /// When the station took the reading, in Unix milliseconds.
    pub at_ms: u64,
}

/// A reading as the readings database holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredReading {
    /// The reading.
    pub id: ReadingId,
    /// Stage, in centimetres.
    pub stage_cm: u32,
    /// Discharge, in litres per second.
    pub discharge_lps: u32,
    /// When the station took the reading, in Unix milliseconds.
    pub at_ms: u64,
    /// The epoch of the database that took it. `0`: no ownership.
    pub epoch: u64,
    /// When the commit returned, in Unix nanoseconds. `None` when the
    /// second write that records it was lost.
    pub committed_at_ns: Option<i64>,
}

#[derive(diesel::QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = BigInt)]
    stage_cm: i64,
    #[diesel(sql_type = BigInt)]
    discharge_lps: i64,
    #[diesel(sql_type = BigInt)]
    at_ms: i64,
    #[diesel(sql_type = BigInt)]
    epoch: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    committed_at_ns: Option<i64>,
}

impl TryFrom<Row> for StoredReading {
    type Error = StoreError;

    fn try_from(row: Row) -> Result<Self, StoreError> {
        Ok(Self {
            id: ReadingId::new(row.id)?,
            stage_cm: u32::try_from(row.stage_cm).map_err(|_| StoreError::Range("stage"))?,
            discharge_lps: u32::try_from(row.discharge_lps)
                .map_err(|_| StoreError::Range("discharge"))?,
            at_ms: u64::try_from(row.at_ms).map_err(|_| StoreError::Range("time"))?,
            epoch: u64::try_from(row.epoch).map_err(|_| StoreError::Range("epoch"))?,
            committed_at_ns: row.committed_at_ns,
        })
    }
}

/// The token of a stored epoch. `0` is no ownership.
fn token(epoch: u64) -> Option<FencingToken> {
    i64::try_from(epoch)
        .ok()
        .and_then(|e| FencingToken::try_from(e).ok())
}

/// The model's word for the framework's answer. A new variant is Stale:
/// it promises nothing.
#[must_use]
pub const fn from_fleet(coverage: FleetCoverage) -> Coverage {
    match coverage {
        FleetCoverage::Covered => Coverage::Covered,
        FleetCoverage::Pending => Coverage::Pending,
        _ => Coverage::Stale,
    }
}

/// Unix nanoseconds of a timestamp, or `None` past the year 2262.
#[must_use]
pub fn unix_ns(at: Timestamp) -> Option<i64> {
    i64::try_from(at.as_nanosecond()).ok()
}

/// One station's readings in its two fleets.
pub struct ReadingStore {
    slug: StationSlug,
    readings: DatabaseFleet,
    hydro: DatabaseFleet<HydroEngine>,
    clock: Arc<dyn ClockSource>,
    boot: String,
    next: AtomicU64,
}

impl std::fmt::Debug for ReadingStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadingStore")
            .field("slug", &self.slug)
            .field("boot", &self.boot)
            .finish_non_exhaustive()
    }
}

impl ReadingStore {
    /// A store for `slug` on two fleets. `boot` makes this process's
    /// reading ids unique.
    ///
    /// # Errors
    ///
    /// [`StoreError::Reading`] when `boot` is not a valid id part.
    pub fn new(
        slug: StationSlug,
        readings: DatabaseFleet,
        hydro: DatabaseFleet<HydroEngine>,
        clock: Arc<dyn ClockSource>,
        boot: &str,
    ) -> Result<Self, StoreError> {
        ReadingId::of(boot, 0)?;
        Ok(Self {
            slug,
            readings,
            hydro,
            clock,
            boot: boot.to_owned(),
            next: AtomicU64::new(0),
        })
    }

    /// The station.
    #[must_use]
    pub const fn slug(&self) -> &StationSlug {
        &self.slug
    }

    /// The default fleet.
    #[must_use]
    pub const fn readings_fleet(&self) -> &DatabaseFleet {
        &self.readings
    }

    /// The hydro fleet.
    #[must_use]
    pub const fn hydro_fleet(&self) -> &DatabaseFleet<HydroEngine> {
        &self.hydro
    }

    fn key(&self) -> Result<FleetDbKey, StoreError> {
        Ok(self.readings.key_for(self.slug.as_str())?)
    }

    async fn open(&self) -> Result<FleetDatabase, StoreError> {
        let db = self.readings.open(&self.key()?).await?;
        let mut conn = db.pool().get().await.map_err(sql)?;
        diesel::sql_query(SCHEMA)
            .execute(&mut *conn)
            .await
            .map_err(sql)?;
        drop(conn);
        Ok(db)
    }

    /// Open both databases and make the table. A standby restores them
    /// here when `restore_missing` is on.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when a fleet refuses the open, for example
    /// `NotOwner` while another host holds the slot.
    pub async fn prepare(&self) -> Result<(), StoreError> {
        drop(self.open().await?);
        let hydro_key = self.hydro.key_for(self.slug.as_str())?;
        drop(self.hydro.open(&hydro_key).await?);
        Ok(())
    }

    /// Commit one reading to both fleets.
    ///
    /// The row goes first. The instant the commit returned is read after
    /// it, then written to the row, as `ReplicaBound::coverage` asks.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when a fleet or a statement fails.
    pub async fn commit(&self, new: NewReading) -> Result<StoredReading, StoreError> {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let id = ReadingId::of(&self.boot, n)?;
        let db = self.open().await?;
        let epoch = db.epoch().map_or(0, FencingToken::get);
        let mut conn = db.pool().get().await.map_err(sql)?;
        diesel::sql_query(
            "INSERT INTO readings (id, stage_cm, discharge_lps, at_ms, epoch) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind::<Text, _>(id.as_str())
        .bind::<BigInt, _>(i64::from(new.stage_cm))
        .bind::<BigInt, _>(i64::from(new.discharge_lps))
        .bind::<BigInt, _>(i64::try_from(new.at_ms).map_err(|_| StoreError::Range("time"))?)
        .bind::<BigInt, _>(i64::try_from(epoch).map_err(|_| StoreError::Range("epoch"))?)
        .execute(&mut *conn)
        .await
        .map_err(sql)?;
        let committed_at_ns = unix_ns(self.clock.now());
        diesel::sql_query("UPDATE readings SET committed_at_ns = ? WHERE id = ?")
            .bind::<Nullable<BigInt>, _>(committed_at_ns)
            .bind::<Text, _>(id.as_str())
            .execute(&mut *conn)
            .await
            .map_err(sql)?;
        drop(conn);
        drop(db);
        let hydro_key = self.hydro.key_for(self.slug.as_str())?;
        let lease = self.hydro.open(&hydro_key).await?;
        let sample = Sample {
            id: id.clone(),
            stage_cm: new.stage_cm,
            discharge_lps: new.discharge_lps,
            at_ms: new.at_ms,
        };
        hydro::append(lease.handle(), &sample)?;
        Ok(StoredReading {
            id,
            stage_cm: new.stage_cm,
            discharge_lps: new.discharge_lps,
            at_ms: new.at_ms,
            epoch,
            committed_at_ns,
        })
    }

    async fn query(&self, sql_text: &str) -> Result<Vec<StoredReading>, StoreError> {
        let db = self.open().await?;
        let mut conn = db.pool().get().await.map_err(sql)?;
        let rows: Vec<Row> = diesel::sql_query(sql_text)
            .load(&mut *conn)
            .await
            .map_err(sql)?;
        rows.into_iter().map(StoredReading::try_from).collect()
    }

    /// Every reading in the readings database, oldest first.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when the fleet or the query fails.
    pub async fn readings(&self) -> Result<Vec<StoredReading>, StoreError> {
        self.query(
            "SELECT id, stage_cm, discharge_lps, at_ms, epoch, committed_at_ns \
             FROM readings ORDER BY seq",
        )
        .await
    }

    /// The newest `limit` readings, oldest first.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when the fleet or the query fails.
    pub async fn recent(&self, limit: u32) -> Result<Vec<StoredReading>, StoreError> {
        let mut rows = self
            .query(&format!(
                "SELECT id, stage_cm, discharge_lps, at_ms, epoch, committed_at_ns \
                 FROM readings ORDER BY seq DESC LIMIT {limit}"
            ))
            .await?;
        rows.reverse();
        Ok(rows)
    }

    /// Every sample in the hydro fleet, oldest first.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when the fleet or the journal fails.
    pub async fn samples(&self) -> Result<Vec<Sample>, StoreError> {
        let key = self.hydro.key_for(self.slug.as_str())?;
        let lease = self.hydro.open(&key).await?;
        Ok(hydro::samples(lease.handle())?)
    }

    /// The replica bound of the readings database. `None` before a tick
    /// proves the replica caught up with this file.
    #[must_use]
    pub fn bound(&self) -> Option<ReplicaBound> {
        self.key()
            .ok()
            .and_then(|key| self.readings.replica_bound(&key))
    }

    /// The replica bound of the hydro database.
    #[must_use]
    pub fn hydro_bound(&self) -> Option<ReplicaBound> {
        self.hydro
            .key_for(self.slug.as_str())
            .ok()
            .and_then(|key| self.hydro.replica_bound(&key))
    }

    /// Whether this process took the reading.
    #[must_use]
    pub fn is_mine(&self, reading: &StoredReading) -> bool {
        reading
            .id
            .as_str()
            .strip_prefix(self.boot.as_str())
            .is_some_and(|rest| rest.starts_with('-'))
    }

    /// The coverage of one reading under the current bound.
    ///
    /// With no bound, a reading of this process is Pending: nothing proves
    /// it shipped. Any other reading is Stale. A reading with no commit
    /// time is Stale: nothing can prove it.
    #[must_use]
    pub fn coverage(&self, reading: &StoredReading) -> Coverage {
        let at = reading
            .committed_at_ns
            .and_then(|ns| Timestamp::from_nanosecond(i128::from(ns)).ok());
        let Some(at) = at else {
            return Coverage::Stale;
        };
        match self.bound() {
            Some(bound) => from_fleet(bound.coverage(at, token(reading.epoch))),
            None if self.is_mine(reading) => Coverage::Pending,
            None => Coverage::Stale,
        }
    }
}
