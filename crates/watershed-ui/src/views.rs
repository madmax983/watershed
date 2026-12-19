//! View models. They are plain data and serialize to JSON for the edge store.

use basin::coverage::Coverage;
use basin::ids::StationSlug;
use basin::lifecycle::StationState;
use basin::river::River;
use serde::{Deserialize, Serialize};

/// How safe a reading is. The map draws it as a line style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Safety {
    /// A copy is known to exist elsewhere.
    Solid,
    /// A copy is on its way.
    Dashed,
    /// A rewind removed it.
    Gone,
}

impl Safety {
    /// The line style for a coverage answer. `None` means the reading is
    /// absent: a rewind removed it. A stale reading that is present came
    /// back from the replica, so it is solid.
    #[must_use]
    pub const fn of(coverage: Option<Coverage>) -> Self {
        match coverage {
            Some(Coverage::Covered | Coverage::Stale) => Self::Solid,
            Some(Coverage::Pending) => Self::Dashed,
            None => Self::Gone,
        }
    }

    /// The CSS class of a reading with this safety.
    #[must_use]
    pub const fn class(self) -> &'static str {
        match self {
            Self::Solid => "reading-solid",
            Self::Dashed => "reading-dashed",
            Self::Gone => "reading-gone",
        }
    }

    /// The words for this safety.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Solid => "safe: a copy exists elsewhere",
            Self::Dashed => "on its way to a copy",
            Self::Gone => "lost in a rewind",
        }
    }
}

/// The latest reading of one gauge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GaugeView {
    /// The station.
    pub slug: StationSlug,
    /// The display name.
    pub name: String,
    /// Water level in centimetres.
    pub stage_cm: u32,
    /// Discharge in litres per second.
    pub discharge_lps: u32,
    /// The station state.
    pub state: StationState,
    /// The safety of the reading.
    pub safety: Safety,
    /// When the reading was taken, as text.
    pub at: String,
    /// When the state started, for a failure state.
    pub since: Option<String>,
}

/// One past reading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingView {
    /// When the reading was taken.
    pub at: String,
    /// Water level in centimetres.
    pub stage_cm: u32,
    /// Discharge in litres per second.
    pub discharge_lps: u32,
    /// The safety of the reading.
    pub safety: Safety,
}

/// Everything a public station page shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StationView {
    /// The station.
    pub slug: StationSlug,
    /// The display name.
    pub name: String,
    /// Latitude in degrees.
    pub latitude: f64,
    /// Longitude in degrees.
    pub longitude: f64,
    /// The latest reading, if any.
    pub latest: Option<GaugeView>,
    /// Recent readings, newest first.
    pub recent: Vec<ReadingView>,
}

impl StationView {
    /// Parse a view from the edge store. `None` when the JSON is not valid.
    #[must_use]
    pub fn parse(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }

    /// The JSON the confluence publishes to the edge store.
    #[must_use]
    pub fn to_json(&self) -> String {
        // A view has only strings, numbers and enums: it always serializes.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// One station on the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapStation {
    /// The station.
    pub slug: StationSlug,
    /// The fixed map position.
    pub x: u16,
    /// The fixed map position.
    pub y: u16,
    /// The station state.
    pub state: StationState,
    /// Discharge in litres per second.
    pub discharge_lps: u32,
    /// When the state started, for a failure state.
    pub since: Option<String>,
}

/// One reach between two stations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapLink {
    /// The upstream station.
    pub from: StationSlug,
    /// The downstream station.
    pub to: StationSlug,
}

/// The whole basin as the console draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapView {
    /// The stations.
    pub stations: Vec<MapStation>,
    /// The reaches.
    pub links: Vec<MapLink>,
    /// The basin total.
    pub total: u64,
    /// Cluster members each station sees, as text.
    pub members: String,
    /// The standby. `None` when the basin has none.
    #[serde(default)]
    pub standby: Option<StandbyView>,
}

/// The result of polling the standby.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StandbyHealth {
    /// The first poll has not finished.
    Checking,
    /// The standby answered and reported this number of members.
    Answering(usize),
    /// The last poll missed, but the standby recently reported this number.
    Retrying(usize),
    /// The standby did not answer within the recent poll window.
    Unreachable,
}

/// The standby process: a spare that can take over a station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandbyView {
    /// The state of the connection to the standby.
    pub health: StandbyHealth,
    /// The station that the standby serves after a takeover.
    pub serving: Option<StationSlug>,
}

impl StandbyView {
    /// The standby's state in words.
    #[must_use]
    pub fn words(&self) -> String {
        let message = match self.health {
            StandbyHealth::Checking => "checking connection".to_owned(),
            StandbyHealth::Answering(n) if self.serving.is_none() => {
                format!("standing by; sees {n} members")
            }
            StandbyHealth::Answering(n) => format!("sees {n} members"),
            StandbyHealth::Retrying(n) => format!("retrying connection; last saw {n} members"),
            StandbyHealth::Unreachable => "not answering".to_owned(),
        };
        match &self.serving {
            Some(slug) => format!("serves {slug}; {message}"),
            None => message,
        }
    }

    /// The text class for the standby's state.
    #[must_use]
    pub const fn class(&self) -> &'static str {
        match self.health {
            StandbyHealth::Checking => "state-starting",
            StandbyHealth::Retrying(_) => "state-frozen",
            StandbyHealth::Unreachable => "state-dry",
            StandbyHealth::Answering(_) if self.serving.is_none() => "state-flowing",
            StandbyHealth::Answering(_) => "state-restoring",
        }
    }
}

impl MapView {
    /// A map of `river` with every station in `state`.
    #[must_use]
    pub fn of_river(river: &River, state: StationState) -> Self {
        Self {
            stations: river
                .stations()
                .iter()
                .map(|s| MapStation {
                    slug: s.slug.clone(),
                    x: s.position.0,
                    y: s.position.1,
                    state,
                    discharge_lps: 0,
                    since: None,
                })
                .collect(),
            links: river
                .stations()
                .iter()
                .filter_map(|s| {
                    s.downstream.as_ref().map(|d| MapLink {
                        from: s.slug.clone(),
                        to: d.clone(),
                    })
                })
                .collect(),
            total: 0,
            members: String::new(),
            standby: None,
        }
    }

    /// The map position of a station.
    #[must_use]
    pub fn position(&self, slug: &StationSlug) -> Option<(u16, u16)> {
        self.stations
            .iter()
            .find(|s| &s.slug == slug)
            .map(|s| (s.x, s.y))
    }

    /// The state of a station.
    #[must_use]
    pub fn state(&self, slug: &StationSlug) -> Option<StationState> {
        self.stations
            .iter()
            .find(|s| &s.slug == slug)
            .map(|s| s.state)
    }
}

/// One reading in the coverage panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageRow {
    /// The reading id.
    pub id: String,
    /// When the reading was taken, as text.
    pub at: String,
    /// Water level in centimetres.
    pub stage_cm: u32,
    /// What the station says now. `None` when the reading is absent.
    pub coverage: Option<Coverage>,
}

impl CoverageRow {
    /// The line style of this reading.
    #[must_use]
    pub const fn safety(&self) -> Safety {
        Safety::of(self.coverage)
    }

    /// The coverage word: covered, pending, stale or lost.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self.coverage {
            Some(Coverage::Covered) => "covered",
            Some(Coverage::Pending) => "pending",
            Some(Coverage::Stale) => "stale",
            None => "lost",
        }
    }
}

/// The coverage of one station, as the confluence saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationCoverage {
    /// The station.
    pub slug: StationSlug,
    /// The process that serves the station now, when it is not the station.
    pub served_by: Option<String>,
    /// True when the station has its reading store open.
    pub ready: bool,
    /// The readings, newest first. Lost readings have no coverage.
    pub rows: Vec<CoverageRow>,
    /// The readings that were pending and then went away.
    pub lost: usize,
    /// The readings that were covered and then went away. Not zero means
    /// invariant I-7 is broken.
    pub broken: usize,
}
