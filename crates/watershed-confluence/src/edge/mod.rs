//! The origin side of the edge lane (Act 4).
//!
//! The confluence mounts the `watershed-estuary` routes, the same source the
//! capsule runs. It keeps its own edge store, fed from the polled gauges,
//! so both lanes render the same view. It publishes each change to the edge
//! host, signed, when a publish target is set.

pub mod publish;
pub mod routes;
pub mod session;
pub mod views;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use autumn_web::Route;
use autumn_web::app::AppBuilder;
use autumn_web::edge::EdgeKv;
use autumn_web::prelude::*;
use basin::ids::StationSlug;
use watershed_ui::StationView;

use crate::console::Console;
use publish::{PublishBatch, PublishEntry, PublishError, PublishReceipt, PublishTarget, Shard};
use session::{RecordIdentity, SessionKey, SessionRecord, SessionRecords};
use views::History;

/// The shard that holds session records: the reader page lives on the
/// `me.` host.
pub const SESSION_SHARD: &str = "me";
/// How long a session record lives.
pub const SESSION_TTL: Duration = Duration::from_hours(1);

/// The current time, in Unix seconds.
#[must_use]
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The origin's edge store: one key per station view.
///
/// A `session:` key is never in this store. The JS host hides those keys
/// from the capsule, and so does the origin.
#[derive(Debug, Default)]
pub struct OriginKv {
    values: RwLock<BTreeMap<String, Vec<u8>>>,
}

impl OriginKv {
    /// Store `value` under `key`. `true` when the stored bytes change.
    pub fn put(&self, key: &str, value: Vec<u8>) -> bool {
        let mut values = self.values.write().unwrap_or_else(PoisonError::into_inner);
        if values.get(key) == Some(&value) {
            return false;
        }
        values.insert(key.to_owned(), value);
        true
    }

    /// Every key and value, as text. This is the `--kv` file format of
    /// `autumn edge serve`.
    #[must_use]
    pub fn snapshot(&self) -> BTreeMap<String, String> {
        self.values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
            .collect()
    }
}

impl EdgeKv for OriginKv {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        if key.starts_with(session::SESSION_KEY_PREFIX) {
            return None;
        }
        self.values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }
}

/// The result of one publish, for the console and the drill.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PublishReport {
    /// The shard.
    pub shard: String,
    /// What the store did, or why the publish failed.
    pub result: Result<PublishReceipt, String>,
}

/// The confluence's edge state. Installed as an `AppState` extension.
#[derive(Debug, Clone)]
pub struct Edge {
    kv: Arc<OriginKv>,
    records: Arc<SessionRecords>,
    history: Arc<Mutex<History>>,
    target: Arc<RwLock<Option<PublishTarget>>>,
    notes: Arc<Mutex<Vec<(StationSlug, String)>>>,
}

impl Default for Edge {
    fn default() -> Self {
        Self {
            kv: Arc::new(OriginKv::default()),
            records: Arc::new(SessionRecords::default()),
            history: Arc::new(Mutex::new(History::default())),
            target: Arc::new(RwLock::new(None)),
            notes: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl Edge {
    /// The edge store, as the origin's `EdgeKv`.
    #[must_use]
    pub fn kv(&self) -> Arc<dyn EdgeKv> {
        Arc::clone(&self.kv) as Arc<dyn EdgeKv>
    }

    /// The origin's identity source.
    #[must_use]
    pub fn identity(&self) -> RecordIdentity {
        RecordIdentity::new(Arc::clone(&self.records))
    }

    /// Store a view under its station key. `true` when the bytes change.
    #[must_use]
    pub fn put_view(&self, view: &StationView) -> bool {
        self.kv.put(
            &watershed_estuary::station_key(&view.slug),
            view.to_json().into_bytes(),
        )
    }

    /// Every view as text, by key.
    #[must_use]
    pub fn snapshot(&self) -> BTreeMap<String, String> {
        self.kv.snapshot()
    }

    /// The publish target, if one is set.
    #[must_use]
    pub fn target(&self) -> Option<PublishTarget> {
        self.target
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Set the publish target.
    pub fn set_target(&self, target: PublishTarget) {
        *self.target.write().unwrap_or_else(PoisonError::into_inner) = Some(target);
    }

    /// Store a record for a new session, and return its key.
    #[must_use]
    pub fn sign_in(&self, session_id: &str, record: &SessionRecord) -> SessionKey {
        let key = session::session_key(session_id);
        self.records.insert(&key, record);
        key
    }

    /// Keep a field note. Only the origin takes writes.
    pub fn add_note(&self, slug: StationSlug, note: String) {
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((slug, note));
    }

    /// Publish one batch to the target, if one is set.
    pub async fn publish(&self, shard: Shard, entries: Vec<PublishEntry>) -> Option<PublishReport> {
        let target = self.target()?;
        let batch = PublishBatch {
            shard,
            version: crate::gauges::now_ms(),
            entries,
        };
        let result = target
            .send(&batch, now_secs())
            .await
            .map_err(|e: PublishError| e.to_string());
        if let Err(err) = &result {
            tracing::warn!(shard = %batch.shard, %err, "edge: the publish failed");
        }
        Some(PublishReport {
            shard: batch.shard.to_string(),
            result,
        })
    }

    /// Publish every station view, one batch per station shard.
    pub async fn publish_all(&self) -> Vec<PublishReport> {
        let mut reports = Vec::new();
        for (key, value) in self.snapshot() {
            let Ok(slug) = StationSlug::new(key.clone()) else {
                continue;
            };
            let entry = PublishEntry::put(key, value.into_bytes());
            if let Some(report) = self.publish(Shard::of_station(&slug), vec![entry]).await {
                reports.push(report);
            }
        }
        reports
    }

    /// Rebuild each station view from the console. Publish the views that
    /// changed. Returns the stations whose view changed.
    pub async fn refresh(&self, console: &Console) -> Vec<StationSlug> {
        let statuses = console.gauges.snapshot();
        let mut changed = Vec::new();
        for spec in console.river.stations() {
            let Some(status) = statuses.get(&spec.slug) else {
                continue;
            };
            let recent = {
                let mut history = self.history.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(gauge) = &status.gauge {
                    history.observe(&spec.slug, gauge);
                }
                history.recent(&spec.slug)
            };
            let view = views::station_view(&spec.slug, spec.position, status, &recent);
            if self.put_view(&view) {
                changed.push(view);
            }
        }
        for view in &changed {
            let entry = PublishEntry::put(
                watershed_estuary::station_key(&view.slug),
                view.to_json().into_bytes(),
            );
            self.publish(Shard::of_station(&view.slug), vec![entry])
                .await;
        }
        changed.into_iter().map(|v| v.slug).collect()
    }
}

fn edge(state: &AppState) -> AutumnResult<Arc<Edge>> {
    state
        .extension::<Edge>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the edge is not installed"))
}

/// Refresh the views every [`crate::console::POLL_EVERY`] until the process
/// stops.
pub async fn refresh_forever(state: AppState) {
    let mut tick = tokio::time::interval(crate::console::POLL_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let (Ok(edge), Some(console)) = (edge(&state), state.extension::<Console>()) {
            edge.refresh(&console).await;
        }
    }
}

/// The edge routes of the confluence: the two estuary pages (one source,
/// two lanes) and the origin-only routes beside them.
#[must_use]
pub fn routes() -> Vec<Route> {
    use watershed_estuary::pages;
    routes![
        pages::station_page,
        pages::me_stations,
        routes::api_edge_kv,
        routes::api_edge_target,
        routes::me_session,
        routes::station_note
    ]
}

/// Mount the edge on the app: routes, the edge store, the identity source
/// and the state. The test helper `tests/edge_common` wires a `TestApp` the
/// same way.
#[must_use]
pub fn mount(app: AppBuilder, edge: &Edge) -> AppBuilder {
    let installed = edge.clone();
    app.routes(routes())
        .with_edge_kv(edge.kv())
        .with_edge_identity_provider(edge.identity())
        .state_initializer(move |state| state.insert_extension(installed))
}
