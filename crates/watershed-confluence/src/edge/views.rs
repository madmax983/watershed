//! Public station views from the console's gauges.
//!
//! A view is a function of the last poll and the reading history, so the
//! same state gives the same JSON, and both lanes render the same bytes.

use std::collections::BTreeMap;

use basin::ids::StationSlug;
use watershed_ui::{GaugeView, ReadingView, Safety, StationView};

use crate::gauges::{Gauge, StationStatus};

/// How many past readings a view keeps.
pub const RECENT: usize = 5;

/// The display name of a station: the slug in words, first letter upper.
#[must_use]
pub fn station_name(slug: &StationSlug) -> String {
    let words = slug.as_str().replace('-', " ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_ascii_uppercase().to_string() + chars.as_str()
    })
}

/// A wall clock time `hh:mm:ss` (UTC) of Unix milliseconds.
#[must_use]
pub fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}",
        (secs / 3600) % 24,
        (secs / 60) % 60,
        secs % 60
    )
}

/// The map position as a place: a fixed, made-up grid near 52 N, 1.5 W.
fn coordinates(position: (u16, u16)) -> (f64, f64) {
    (
        52.0 - f64::from(position.1) / 1000.0,
        -1.5 + f64::from(position.0) / 1000.0,
    )
}

/// The reading as a past reading. Coverage (Act 3) is not known here, so
/// each reading is on its way to a copy.
fn reading(gauge: &Gauge) -> ReadingView {
    ReadingView {
        at: clock(gauge.at_ms),
        stage_cm: gauge.stage_cm,
        discharge_lps: gauge.discharge_lps,
        safety: Safety::Dashed,
    }
}

/// The public view of one station.
#[must_use]
pub fn station_view(
    slug: &StationSlug,
    position: (u16, u16),
    status: &StationStatus,
    recent: &[ReadingView],
) -> StationView {
    let name = station_name(slug);
    let (latitude, longitude) = coordinates(position);
    StationView {
        slug: slug.clone(),
        name: name.clone(),
        latitude,
        longitude,
        latest: status.gauge.as_ref().map(|g| GaugeView {
            slug: slug.clone(),
            name,
            stage_cm: g.stage_cm,
            discharge_lps: g.discharge_lps,
            state: status.state,
            safety: Safety::Dashed,
            at: clock(g.at_ms),
            since: status.since_ms.map(clock),
        }),
        recent: recent.to_vec(),
    }
}

/// The last [`RECENT`] distinct readings of each station, newest first.
#[derive(Debug, Default)]
pub struct History {
    readings: BTreeMap<StationSlug, Vec<(u64, ReadingView)>>,
}

impl History {
    /// Record a gauge. A reading with the time of the newest one is the
    /// same reading, and changes nothing.
    pub fn observe(&mut self, slug: &StationSlug, gauge: &Gauge) {
        let list = self.readings.entry(slug.clone()).or_default();
        if list.first().is_some_and(|(at, _)| *at == gauge.at_ms) {
            return;
        }
        list.insert(0, (gauge.at_ms, reading(gauge)));
        list.truncate(RECENT);
    }

    /// The readings of one station, newest first.
    #[must_use]
    pub fn recent(&self, slug: &StationSlug) -> Vec<ReadingView> {
        self.readings
            .get(slug)
            .map(|list| list.iter().map(|(_, r)| r.clone()).collect())
            .unwrap_or_default()
    }
}
