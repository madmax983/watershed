//! The origin side of the edge lane (Act 4).
//!
//! The confluence mounts the `watershed-estuary` routes, the same source the
//! capsule runs. It keeps its own edge store, fed from the polled gauges,
//! so both lanes render the same view. When a publish target is set, it
//! sends each changed view through the plugin's `EdgePublisher`, and sends
//! a failed view again on the next sync. Session records go through the
//! plugin's `EdgeSessionStore` ([`sessions`]).

pub mod local;
pub mod routes;
pub mod seed;
pub mod sessions;
pub mod target;
pub mod views;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use autumn_plugin_cloudflare::{EdgeEntry, SESSION_KEY_PREFIX};
use autumn_web::Route;
use autumn_web::app::AppBuilder;
use autumn_web::edge::EdgeKv;
use autumn_web::prelude::*;
use basin::ids::StationSlug;
use watershed_ui::StationView;

use crate::console::Console;
use seed::{Account, AdminToken};
use sessions::{SessionIdentity, SessionStore};
use target::EdgeTarget;
use views::History;

/// The most field notes the origin keeps. Older notes go first.
pub const MAX_NOTES: usize = watershed_station::sketches::MAX_NOTES;
/// The longest field note, in bytes.
pub const MAX_NOTE_LEN: usize = watershed_station::sketches::MAX_NOTE_LEN;
/// The longest time one view publish waits for the edge host.
pub const VIEW_PUBLISH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The current time, in Unix seconds.
#[must_use]
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A new publish version: the time in Unix milliseconds, and always more
/// than the last version this process gave.
#[must_use]
pub fn next_version() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::gauges::now_ms();
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(last.saturating_add(1));
        match LAST.compare_exchange_weak(last, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

/// One value of the origin store and the version of its write.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    bytes: Vec<u8>,
    version: u64,
}

/// The origin's edge store: one key per station view.
///
/// Each write gets a new version, so a publish of the value carries the
/// version of the write and an older value never wins at the edge.
///
/// A `session:` key is never in this store. The JS host hides those keys
/// from the capsule, and so does the origin.
#[derive(Debug, Default)]
pub struct OriginKv {
    values: RwLock<BTreeMap<String, Stored>>,
}

impl OriginKv {
    /// Store `value` under `key`. `true` when the stored bytes change.
    pub fn put(&self, key: &str, value: Vec<u8>) -> bool {
        let mut values = self.values.write().unwrap_or_else(PoisonError::into_inner);
        if values.get(key).is_some_and(|s| s.bytes == value) {
            return false;
        }
        let stored = Stored {
            bytes: value,
            version: next_version(),
        };
        values.insert(key.to_owned(), stored);
        true
    }

    /// The value under `key` and the version of its write.
    #[must_use]
    pub fn entry(&self, key: &str) -> Option<(Vec<u8>, u64)> {
        self.values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .map(|s| (s.bytes.clone(), s.version))
    }

    /// Every key.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    /// Every key and value, as text. This is the `--kv` file format of
    /// `autumn edge serve`.
    #[must_use]
    pub fn snapshot(&self) -> BTreeMap<String, String> {
        self.values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(k, v)| (k.clone(), String::from_utf8_lossy(&v.bytes).into_owned()))
            .collect()
    }
}

impl EdgeKv for OriginKv {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        if key.starts_with(SESSION_KEY_PREFIX) {
            return None;
        }
        self.values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .map(|s| s.bytes.clone())
    }
}

/// What the edge store did with a publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct PublishReceipt {
    /// Entries written.
    pub written: usize,
    /// Entries skipped because the store has a newer version.
    pub stale: usize,
}

/// The result of one publish, for the console and the drill.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PublishReport {
    /// The shard.
    pub shard: String,
    /// What the store did, or why the publish failed.
    pub result: Result<PublishReceipt, String>,
}

/// One publish target and the version of each view that it has taken.
#[derive(Debug)]
struct Sink {
    target: EdgeTarget,
    published: Mutex<BTreeMap<String, u64>>,
}

impl Sink {
    const fn new(target: EdgeTarget) -> Self {
        Self {
            target,
            published: Mutex::new(BTreeMap::new()),
        }
    }

    fn has(&self, key: &str, version: u64) -> bool {
        self.published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .is_some_and(|v| *v >= version)
    }

    fn mark(&self, key: &str, version: u64) {
        let mut published = self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let slot = published.entry(key.to_owned()).or_default();
        *slot = (*slot).max(version);
        drop(published);
    }
}

/// Who may sign in and who may change the publish target.
#[derive(Debug, Clone, Default)]
struct Access {
    account: Option<Account>,
    admin: Option<AdminToken>,
    target_hosts: Vec<String>,
}

/// Why a publish target is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the publish target host `{0}` is not loopback and not in WATERSHED_EDGE_HOSTS")]
pub struct HostRefused(pub String);

/// Why a field note is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a field note has at most {MAX_NOTE_LEN} bytes, not {0}")]
pub struct NoteTooLong(pub usize);

/// The confluence's edge state. Installed as an `AppState` extension.
///
/// `Edge::default()` has no account and no admin token: it refuses every
/// sign-in and every new publish target.
#[derive(Debug, Clone)]
pub struct Edge {
    kv: Arc<OriginKv>,
    sessions: SessionStore,
    history: Arc<Mutex<History>>,
    sink: Arc<RwLock<Option<Arc<Sink>>>>,
    notes: Arc<Mutex<VecDeque<(StationSlug, String)>>>,
    access: Arc<Access>,
}

impl Default for Edge {
    fn default() -> Self {
        Self {
            kv: Arc::new(OriginKv::default()),
            sessions: SessionStore::default(),
            history: Arc::new(Mutex::new(History::default())),
            sink: Arc::new(RwLock::new(None)),
            notes: Arc::new(Mutex::new(VecDeque::new())),
            access: Arc::new(Access::default()),
        }
    }
}

impl Edge {
    /// This edge, with the one reader `account`.
    #[must_use]
    pub fn with_account(mut self, account: Account) -> Self {
        Arc::make_mut(&mut self.access).account = Some(account);
        self
    }

    /// This edge, with the admin token for the publish target.
    #[must_use]
    pub fn with_admin(mut self, token: AdminToken) -> Self {
        Arc::make_mut(&mut self.access).admin = Some(token);
        self
    }

    /// This edge, with more publish target hosts than loopback.
    #[must_use]
    pub fn with_target_hosts<I, S>(mut self, hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Arc::make_mut(&mut self.access).target_hosts = hosts
            .into_iter()
            .map(|h| h.into().to_ascii_lowercase())
            .collect();
        self
    }

    /// `true` when `user` and `password` are the seeded account's.
    #[must_use]
    pub fn check_account(&self, user: &str, password: &str) -> bool {
        self.access
            .account
            .as_ref()
            .is_some_and(|a| a.check(user, password))
    }

    /// `true` when `token` is the admin token.
    #[must_use]
    pub fn check_admin(&self, token: &str) -> bool {
        self.access.admin.as_ref().is_some_and(|t| t.check(token))
    }

    /// Check that `target` is a loopback host or a listed host.
    ///
    /// # Errors
    ///
    /// [`HostRefused`] for any other host.
    pub fn check_target_host(&self, target: &EdgeTarget) -> Result<(), HostRefused> {
        if target.is_loopback() || self.access.target_hosts.iter().any(|h| h == target.host()) {
            Ok(())
        } else {
            Err(HostRefused(target.host().to_owned()))
        }
    }

    /// Check the host of `target`, then set it.
    ///
    /// # Errors
    ///
    /// [`HostRefused`] for a host that is not loopback and not listed.
    pub fn set_checked_target(&self, target: EdgeTarget) -> Result<(), HostRefused> {
        self.check_target_host(&target)?;
        self.set_target(target);
        Ok(())
    }

    /// The edge store, as the origin's `EdgeKv`.
    #[must_use]
    pub fn kv(&self) -> Arc<dyn EdgeKv> {
        Arc::clone(&self.kv) as Arc<dyn EdgeKv>
    }

    /// The session store. Install it with `with_session_store`.
    #[must_use]
    pub fn sessions(&self) -> SessionStore {
        self.sessions.clone()
    }

    /// The origin's identity source: the same session store.
    #[must_use]
    pub fn identity(&self) -> SessionIdentity {
        SessionIdentity::new(self.sessions.clone())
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
    pub fn target(&self) -> Option<EdgeTarget> {
        self.sink().map(|s| s.target.clone())
    }

    fn sink(&self) -> Option<Arc<Sink>> {
        self.sink
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Set the publish target. The next sync sends it every view. The next
    /// session save publishes its record to it. A session saved before
    /// is not published, and its rotation sends this target no tombstone.
    ///
    /// The sink lock is held for the whole change, so two changes at the
    /// same time cannot send views to one host and sessions to another.
    pub fn set_target(&self, target: EdgeTarget) {
        let mut sink = self.sink.write().unwrap_or_else(PoisonError::into_inner);
        self.sessions.set_target(&target);
        *sink = Some(Arc::new(Sink::new(target)));
        drop(sink);
    }

    /// Keep a field note. Only the origin takes writes. The store keeps the
    /// newest [`MAX_NOTES`] notes.
    ///
    /// # Errors
    ///
    /// [`NoteTooLong`] for a note of more than [`MAX_NOTE_LEN`] bytes.
    pub fn add_note(&self, slug: StationSlug, note: String) -> Result<(), NoteTooLong> {
        if note.len() > MAX_NOTE_LEN {
            return Err(NoteTooLong(note.len()));
        }
        let mut notes = self.notes.lock().unwrap_or_else(PoisonError::into_inner);
        while notes.len() >= MAX_NOTES {
            notes.pop_front();
        }
        notes.push_back((slug, note));
        drop(notes);
        Ok(())
    }

    /// The field notes, oldest first.
    #[must_use]
    pub fn notes(&self) -> Vec<(StationSlug, String)> {
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Send each station view that the target does not have yet: a view
    /// that changed, a view whose publish failed, or each view after a new
    /// target. One attempt per view; a failed view waits for the next sync.
    /// Each publish waits at most [`VIEW_PUBLISH_TIMEOUT`]. When the host
    /// does not answer in that time, the sync stops and the other views
    /// wait for the next sync. Each publish reads the value and its version when it
    /// is sent. Returns one report per publish.
    pub async fn sync(&self) -> Vec<PublishReport> {
        let Some(sink) = self.sink() else {
            return Vec::new();
        };
        let publisher = sink.target.publisher().clone().attempts(1);
        let mut reports = Vec::new();
        for key in self.kv.keys() {
            let Ok(slug) = StationSlug::new(key.clone()) else {
                continue;
            };
            let Some((value, version)) = self.kv.entry(&key) else {
                continue;
            };
            if sink.has(&key, version) {
                continue;
            }
            // A slug is always a valid shard name.
            let shard = slug.as_str();
            let publish = publisher.publish(shard, version, [EdgeEntry::put(key.clone(), value)]);
            let answer = tokio::time::timeout(VIEW_PUBLISH_TIMEOUT, publish).await;
            let silent = answer.is_err();
            let result = answer.map_or_else(
                |_| {
                    Err(format!(
                        "the edge host did not answer in {} s",
                        VIEW_PUBLISH_TIMEOUT.as_secs()
                    ))
                },
                |result| {
                    result
                        .map(|r| PublishReceipt {
                            written: r.written,
                            stale: r.stale,
                        })
                        .map_err(|e| e.to_string())
                },
            );
            match &result {
                Ok(_) => sink.mark(&key, version),
                Err(err) => tracing::warn!(shard, %err, "edge: the publish failed"),
            }
            reports.push(PublishReport {
                shard: shard.to_owned(),
                result,
            });
            if silent {
                break;
            }
        }
        reports
    }

    /// Rebuild each station view from the console and store it. Returns
    /// the stations whose view changed. [`Edge::sync`] publishes them.
    pub fn refresh(&self, console: &Console) -> Vec<StationSlug> {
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
                changed.push(view.slug);
            }
        }
        changed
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
            edge.refresh(&console);
        }
    }
}

/// Sync the edge store every [`crate::console::POLL_EVERY`] until the
/// process stops. A slow edge host delays this loop only, not the refresh.
pub async fn sync_forever(state: AppState) {
    let mut tick = tokio::time::interval(crate::console::POLL_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let Ok(edge) = edge(&state) {
            edge.sync().await;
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

/// Mount the edge on the app: routes, the edge store, the identity source,
/// the session store and the state.
///
/// The test helper `tests/edge_common` wires a `TestApp` the same way;
/// `tests/edge_start.rs` checks this wiring in the real binary.
#[must_use]
pub fn mount(app: AppBuilder, edge: &Edge) -> AppBuilder {
    let installed = edge.clone();
    app.routes(routes())
        .with_edge_kv(edge.kv())
        .with_edge_identity_provider(edge.identity())
        .with_session_store(edge.sessions())
        .state_initializer(move |state| state.insert_extension(installed))
}
