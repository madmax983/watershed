//! The river graph: stations, and which station is downstream of each.

use std::collections::{BTreeMap, BTreeSet};

use crate::flow::FlowRule;
use crate::ids::{StationSlug, is_valid};

/// The most stations a river can have.
///
/// Six stations, one standby and the confluence make eight cluster members.
/// Autumn's own cluster evidence stops at ten.
pub const MAX_STATIONS: usize = 6;

/// The role of a station on the river.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// No station is upstream.
    Headwater,
    /// Between the headwaters and the mouth.
    Mid,
    /// The last station. Nothing is downstream.
    Mouth,
}

/// One station on the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationSpec {
    /// The station name.
    pub slug: StationSlug,
    /// The next station downstream. `None` for the mouth.
    pub downstream: Option<StationSlug>,
    /// The fixed position on the map drawing.
    pub position: (u16, u16),
}

/// A valid river: a tree that drains to one mouth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct River {
    stations: Vec<StationSpec>,
    order: Vec<StationSlug>,
    mouth: StationSlug,
}

/// Why a river is not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RiverError {
    /// The river has no stations.
    #[error("a river needs at least one station")]
    Empty,
    /// Two stations have the same slug.
    #[error("station {0} is listed twice")]
    Duplicate(StationSlug),
    /// A downstream slug is not a station.
    #[error("downstream station {0} does not exist")]
    UnknownDownstream(StationSlug),
    /// The river does not have exactly one mouth.
    #[error("a river needs one mouth, not {0}")]
    Mouths(usize),
    /// The downstream links make a loop.
    #[error("the downstream links make a loop")]
    Cycle,
    /// There are more than [`MAX_STATIONS`] stations.
    #[error("a river has at most {MAX_STATIONS} stations, not {0}")]
    TooMany(usize),
}

/// The stations of [`River::watershed`]: slug, downstream, map position.
const WATERSHED: [(&str, Option<&str>, (u16, u16)); 6] = [
    ("alder", Some("cedar"), (80, 60)),
    ("birch", Some("cedar"), (80, 220)),
    ("cedar", Some("elm"), (260, 140)),
    ("dunlin", Some("elm"), (260, 320)),
    ("elm", Some("fen"), (440, 230)),
    ("fen", None, (620, 230)),
];

/// The topological order that [`River::new`] gives for [`WATERSHED`].
/// A river test checks that the two agree.
const WATERSHED_ORDER: [&str; 6] = ["alder", "birch", "dunlin", "cedar", "elm", "fen"];

/// The mouth of [`WATERSHED`].
const WATERSHED_MOUTH: &str = "fen";

/// Every fixed slug is valid, or the crate does not compile.
const _: () = {
    let mut i = 0;
    while i < WATERSHED.len() {
        let (name, down, _) = WATERSHED[i];
        assert!(is_valid(name), "a fixed station slug is not valid");
        if let Some(down) = down {
            assert!(is_valid(down), "a fixed downstream slug is not valid");
        }
        assert!(
            is_valid(WATERSHED_ORDER[i]),
            "a fixed order slug is not valid"
        );
        i += 1;
    }
    assert!(is_valid(WATERSHED_MOUTH), "the fixed mouth is not valid");
};

impl River {
    /// Make a river from station specs.
    ///
    /// # Errors
    ///
    /// Returns a [`RiverError`] when the specs do not make one tree with one
    /// mouth.
    pub fn new(stations: Vec<StationSpec>) -> Result<Self, RiverError> {
        if stations.is_empty() {
            return Err(RiverError::Empty);
        }
        if stations.len() > MAX_STATIONS {
            return Err(RiverError::TooMany(stations.len()));
        }
        let mut seen = BTreeSet::new();
        for s in &stations {
            if !seen.insert(&s.slug) {
                return Err(RiverError::Duplicate(s.slug.clone()));
            }
        }
        for d in stations.iter().filter_map(|s| s.downstream.as_ref()) {
            if !seen.contains(d) {
                return Err(RiverError::UnknownDownstream(d.clone()));
            }
        }
        let mut mouths = stations.iter().filter(|s| s.downstream.is_none());
        let (Some(mouth), None) = (mouths.next(), mouths.next()) else {
            let n = stations.iter().filter(|s| s.downstream.is_none()).count();
            return Err(RiverError::Mouths(n));
        };
        let mouth = mouth.slug.clone();
        let order = topo_sort(&stations).ok_or(RiverError::Cycle)?;
        Ok(Self {
            stations,
            order,
            mouth,
        })
    }

    /// The Watershed basin: six stations that drain to `fen`.
    ///
    /// ```text
    /// alder ─┐
    ///        ├─ cedar ─┐
    /// birch ─┘         ├─ elm ── fen
    /// dunlin ──────────┘
    /// ```
    #[must_use]
    pub fn watershed() -> Self {
        let slug = StationSlug::from_checked;
        Self {
            stations: WATERSHED
                .iter()
                .map(|&(name, down, position)| StationSpec {
                    slug: slug(name),
                    downstream: down.map(slug),
                    position,
                })
                .collect(),
            order: WATERSHED_ORDER.iter().copied().map(slug).collect(),
            mouth: slug(WATERSHED_MOUTH),
        }
    }

    /// The number of stations.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.stations.len()
    }

    /// Always false: a valid river has at least one station.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.stations.is_empty()
    }

    /// All station specs, in the order given.
    #[must_use]
    pub fn stations(&self) -> &[StationSpec] {
        &self.stations
    }

    /// The spec of one station.
    #[must_use]
    pub fn spec(&self, slug: &StationSlug) -> Option<&StationSpec> {
        self.stations.iter().find(|s| &s.slug == slug)
    }

    /// The mouth: the last station.
    #[must_use]
    pub const fn mouth(&self) -> &StationSlug {
        &self.mouth
    }

    /// Stations with no station upstream, in the order given.
    pub fn headwaters(&self) -> impl Iterator<Item = &StationSlug> {
        self.stations
            .iter()
            .filter(|s| self.upstream(&s.slug).next().is_none())
            .map(|s| &s.slug)
    }

    /// Stations that drain into `slug`, in the order given.
    pub fn upstream<'a>(
        &'a self,
        slug: &StationSlug,
    ) -> impl Iterator<Item = &'a StationSlug> + use<'a> {
        let slug = slug.clone();
        self.stations
            .iter()
            .filter(move |s| s.downstream.as_ref() == Some(&slug))
            .map(|s| &s.slug)
    }

    /// The station that `slug` drains into.
    #[must_use]
    pub fn downstream(&self, slug: &StationSlug) -> Option<&StationSlug> {
        self.spec(slug).and_then(|s| s.downstream.as_ref())
    }

    /// The role of a station, or `None` when it is not on this river.
    #[must_use]
    pub fn kind(&self, slug: &StationSlug) -> Option<Kind> {
        let spec = self.spec(slug)?;
        Some(if spec.downstream.is_none() {
            Kind::Mouth
        } else if self.upstream(slug).next().is_none() {
            Kind::Headwater
        } else {
            Kind::Mid
        })
    }

    /// All stations, each before the station it drains into.
    #[must_use]
    pub fn topo_order(&self) -> &[StationSlug] {
        &self.order
    }

    /// Discharge at each station for one step of rain.
    ///
    /// A station with no rain entry gets no rain.
    #[must_use]
    pub fn route(
        &self,
        rule: &FlowRule,
        rain_mm: &BTreeMap<StationSlug, u32>,
    ) -> BTreeMap<StationSlug, u32> {
        let mut out: BTreeMap<StationSlug, u32> = BTreeMap::new();
        for slug in &self.order {
            let inflow: Vec<u32> = self
                .upstream(slug)
                .map(|u| out.get(u).copied().unwrap_or(0))
                .collect();
            let rain = rain_mm.get(slug).copied().unwrap_or(0);
            out.insert(slug.clone(), rule.discharge(&inflow, rain));
        }
        out
    }
}

/// Kahn's sort. `None` when the links make a loop.
fn topo_sort(stations: &[StationSpec]) -> Option<Vec<StationSlug>> {
    let mut indegree: BTreeMap<&StationSlug, usize> =
        stations.iter().map(|s| (&s.slug, 0)).collect();
    for d in stations.iter().filter_map(|s| s.downstream.as_ref()) {
        *indegree.entry(d).or_insert(0) += 1;
    }
    let mut ready: Vec<&StationSlug> = stations
        .iter()
        .map(|s| &s.slug)
        .filter(|s| indegree.get(s) == Some(&0))
        .collect();
    ready.reverse();
    let mut order = Vec::with_capacity(stations.len());
    while let Some(slug) = ready.pop() {
        order.push(slug.clone());
        let down = stations
            .iter()
            .find(|s| &s.slug == slug)
            .and_then(|s| s.downstream.as_ref());
        if let Some(d) = down
            && let Some(n) = indegree.get_mut(d)
        {
            *n -= 1;
            if *n == 0 {
                ready.insert(0, d);
            }
        }
    }
    (order.len() == stations.len()).then_some(order)
}
