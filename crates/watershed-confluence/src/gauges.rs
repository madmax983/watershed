//! The confluence reads every station over iroh with a checked wire client.
//!
//! `#[contract_checked]` fails the build if a station stops producing a
//! field read here. This is invariant I-4.

use std::collections::BTreeMap;
use std::sync::{PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use autumn_web::prelude::*;
use autumn_web::wire::WireError;
use basin::ids::StationSlug;
use basin::lifecycle::{StationEvent, StationState};
use watershed_station::api::{
    Dial, DialResult, Rain, basin_endpoint, dial_endpoint, level_endpoint, rain_endpoint,
};

/// A station that does not answer for this long is dry.
pub const DRY_AFTER: Duration = Duration::from_secs(3);
/// How long the confluence waits for one station call.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(2);
/// A restoring station that does not answer for this long is dry.
///
/// A restarted process keeps its endpoint id and port. The confluence's
/// iroh client keeps the connection to the dead process until the QUIC
/// idle timeout (30 s) ends, so a healthy restart is silent for that long.
pub const BOOT_DEADLINE: Duration = Duration::from_secs(90);

wire_client! {
    name = StationClient,
    endpoints = [level_endpoint, basin_endpoint, rain_endpoint, dial_endpoint]
}

/// What the confluence keeps of a station's level.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Gauge {
    /// The station.
    pub station: StationSlug,
    /// Stage, in centimetres.
    pub stage_cm: u32,
    /// Discharge, in litres per second.
    pub discharge_lps: u32,
    /// Last reading, in Unix milliseconds.
    pub at_ms: u64,
}

/// What the confluence keeps of a station's cluster view.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Membership {
    /// The basin total this station sees.
    pub total: u64,
    /// Members this station sees, itself included.
    pub members: usize,
    /// Readings this station committed.
    pub readings: u64,
}

/// Read one station's level. Every field read here is checked at build time.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[contract_checked(client = StationClient)]
pub async fn read_gauge(station: StationClient) -> Result<Gauge, WireError> {
    let level = station.level(NoBody).await?;
    Ok(Gauge {
        station: level.station,
        stage_cm: level.stage_cm,
        discharge_lps: level.discharge_lps,
        at_ms: level.at_ms,
    })
}

/// Read one station's view of the cluster.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[contract_checked(client = StationClient)]
pub async fn read_membership(station: StationClient) -> Result<Membership, WireError> {
    let view = station.basin(NoBody).await?;
    Ok(Membership {
        total: view.total,
        members: view.members.len(),
        readings: view.readings,
    })
}

/// Make it rain on one station.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[contract_checked(client = StationClient)]
pub async fn send_rain(station: StationClient, mm: u32) -> Result<u32, WireError> {
    let level = station.rain(Rain { mm }).await?;
    Ok(level.discharge_lps)
}

/// Ask one station to call `url`.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[contract_checked(client = StationClient)]
pub async fn ask_dial(station: StationClient, url: String) -> Result<DialResult, WireError> {
    station.dial(Dial { url }).await
}

/// The current time, in Unix milliseconds.
#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// What the console knows about one station.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StationStatus {
    /// The console state.
    pub state: StationState,
    /// When the station entered a failure state, in Unix milliseconds.
    pub since_ms: Option<u64>,
    /// The last answer the station gave, in Unix milliseconds.
    pub last_ok_ms: Option<u64>,
    /// The last level read.
    pub gauge: Option<Gauge>,
    /// The last cluster view read.
    pub membership: Option<Membership>,
    /// When the state last changed, in Unix milliseconds.
    #[serde(skip)]
    changed_ms: u64,
    /// Polls with no answer since the last answer or state change.
    #[serde(skip)]
    misses: u32,
    /// The count of state changes. A poll result that was read before a
    /// change is out of date.
    #[serde(skip)]
    generation: u64,
}

impl StationStatus {
    /// A station that has not answered yet.
    #[must_use]
    pub const fn starting() -> Self {
        Self {
            state: StationState::Starting,
            since_ms: None,
            last_ok_ms: None,
            gauge: None,
            membership: None,
            changed_ms: 0,
            misses: 0,
            generation: 0,
        }
    }

    /// The count of state changes. Read it before a poll, and give it to
    /// [`Self::observe_store`] with the result.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Apply an event. An event that the state does not allow changes
    /// nothing, and the result says so.
    pub const fn apply(&mut self, event: StationEvent, now_ms: u64) -> bool {
        match self.state.next(event) {
            Ok(next) => {
                self.state = next;
                self.since_ms = match next {
                    StationState::Dry | StationState::Frozen | StationState::Restoring => {
                        Some(now_ms)
                    }
                    StationState::Starting | StationState::Flowing => None,
                };
                self.changed_ms = now_ms;
                self.misses = 0;
                self.generation = self.generation.wrapping_add(1);
                true
            }
            Err(_) => false,
        }
    }

    /// Record one poll of the level.
    ///
    /// A station that answers the first time flows. A flowing station that
    /// is silent for [`DRY_AFTER`] goes dry; a restoring one, for
    /// [`BOOT_DEADLINE`]. Silence counts from the last answer or the last
    /// state change. One miss is not enough: the poll that was in flight
    /// at a change can time out after it. A frozen station stays frozen.
    pub fn observe(&mut self, answer: Option<(Gauge, Option<Membership>)>, now_ms: u64) {
        let Some((gauge, membership)) = answer else {
            self.misses = self.misses.saturating_add(1);
            let limit = match self.state {
                StationState::Flowing => DRY_AFTER,
                StationState::Restoring => BOOT_DEADLINE,
                StationState::Starting | StationState::Frozen | StationState::Dry => return,
            };
            let heard = self.last_ok_ms.unwrap_or(0).max(self.changed_ms);
            let silent_ms = now_ms.saturating_sub(heard);
            let limit_ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
            if self.misses >= 2 && silent_ms >= limit_ms {
                self.apply(StationEvent::Killed, now_ms);
            }
            return;
        };
        self.misses = 0;
        self.last_ok_ms = Some(now_ms);
        self.gauge = Some(gauge);
        if membership.is_some() {
            self.membership = membership;
        }
        if self.state == StationState::Starting {
            self.apply(StationEvent::Ready, now_ms);
        }
    }

    /// Record one coverage answer, read at `generation`. A restoring
    /// station is restored when its reading store is open. An answer read
    /// before the last state change is ignored.
    pub fn observe_store(&mut self, generation: u64, ready: bool, now_ms: u64) {
        if generation == self.generation && ready && self.state == StationState::Restoring {
            self.apply(StationEvent::Restored, now_ms);
        }
    }
}

/// The console's view of every station.
#[derive(Debug, Default)]
pub struct Gauges {
    statuses: RwLock<BTreeMap<StationSlug, StationStatus>>,
}

impl Gauges {
    /// Every station starts as [`StationState::Starting`].
    #[must_use]
    pub fn new(stations: impl IntoIterator<Item = StationSlug>) -> Self {
        Self {
            statuses: RwLock::new(
                stations
                    .into_iter()
                    .map(|s| (s, StationStatus::starting()))
                    .collect(),
            ),
        }
    }

    /// A copy of every status.
    #[must_use]
    pub fn snapshot(&self) -> BTreeMap<StationSlug, StationStatus> {
        self.statuses
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Change one status.
    pub fn update<R>(
        &self,
        slug: &StationSlug,
        f: impl FnOnce(&mut StationStatus) -> R,
    ) -> Option<R> {
        self.statuses
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(slug)
            .map(f)
    }
}
