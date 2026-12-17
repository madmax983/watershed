//! The origin side of the edge lane (Act 4).
//!
//! The confluence mounts the `watershed-estuary` routes, the same source the
//! capsule runs. It keeps its own edge store, fed from the polled gauges,
//! so both lanes render the same view. It publishes each change to the edge
//! host, signed, when a publish target is set, and sends a failed publish
//! again on the next sync. Session records go the same way: a sign-in, a
//! sign-out and a record that the origin drops each wait in the sink
//! until the target takes them.

pub mod local;
pub mod publish;
pub mod routes;
pub mod seed;
pub mod session;
pub mod views;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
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
use seed::{Account, AdminToken};
use session::{MAX_SESSION_RECORDS, RecordIdentity, SessionKey, SessionRecord, SessionRecords};
use views::History;

/// The most field notes the origin keeps. Older notes go first.
pub const MAX_NOTES: usize = watershed_station::sketches::MAX_NOTES;
/// The longest field note, in bytes.
pub const MAX_NOTE_LEN: usize = watershed_station::sketches::MAX_NOTE_LEN;

/// The shard that holds session records: the reader page lives on the
/// `me.` host.
pub const SESSION_SHARD: &str = "me";
/// How long a session record lives.
pub const SESSION_TTL: Duration = Duration::from_hours(1);
/// The most session changes that wait for the target. Puts are at most
/// [`MAX_SESSION_RECORDS`]; the rest of the room is for deletes.
pub const MAX_PENDING_SESSIONS: usize = 2 * MAX_SESSION_RECORDS;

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
        if key.starts_with(session::SESSION_KEY_PREFIX) {
            return None;
        }
        self.values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .map(|s| s.bytes.clone())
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

/// A session put (`Some`) or delete (`None`) that waits for the target,
/// the version it got when it was queued, and the expiry of the record.
#[derive(Debug, Clone)]
struct SessionChange {
    value: Option<Vec<u8>>,
    version: u64,
    expires_at: u64,
}

/// One publish target, the version of each key that it has taken, and
/// the session changes that it has not taken yet.
#[derive(Debug)]
struct Sink {
    target: PublishTarget,
    published: Mutex<BTreeMap<String, u64>>,
    sessions: Mutex<BTreeMap<SessionKey, SessionChange>>,
}

impl Sink {
    const fn new(target: PublishTarget) -> Self {
        Self {
            target,
            published: Mutex::new(BTreeMap::new()),
            sessions: Mutex::new(BTreeMap::new()),
        }
    }

    /// Queue a put (`Some`) or a delete (`None`) of `key`, for a record
    /// that expires at `expires_at`. It replaces a change of `key` that
    /// still waits. At most [`MAX_PENDING_SESSIONS`] changes wait.
    fn queue(&self, key: &SessionKey, value: Option<Vec<u8>>, expires_at: u64) {
        let change = SessionChange {
            value,
            version: next_version(),
            expires_at,
        };
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.insert(key.clone(), change);
        let dropped = trim(&mut sessions, now_secs());
        drop(sessions);
        if dropped > 0 {
            tracing::warn!(dropped, "edge: the session queue is full");
        }
    }

    /// Each session change that waits, or only those of `keys`.
    fn pending(&self, keys: Option<&[SessionKey]>) -> Vec<(SessionKey, SessionChange)> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(k, _)| keys.is_none_or(|keys| keys.contains(k)))
            .map(|(k, c)| (k.clone(), c.clone()))
            .collect()
    }

    /// Each delete that waits, for a record that is live at `now`.
    fn live_deletes(&self, now: u64) -> Vec<(SessionKey, u64)> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, c)| c.value.is_none() && c.expires_at > now)
            .map(|(k, c)| (k.clone(), c.expires_at))
            .collect()
    }

    /// The target took `version` of `key`. A newer change still waits.
    fn taken(&self, key: &SessionKey, version: u64) {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        if sessions.get(key).is_some_and(|c| c.version == version) {
            sessions.remove(key);
        }
        drop(sessions);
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
    records: Arc<SessionRecords>,
    history: Arc<Mutex<History>>,
    sink: Arc<RwLock<Option<Arc<Sink>>>>,
    notes: Arc<Mutex<VecDeque<(StationSlug, String)>>>,
    access: Arc<Access>,
}

impl Default for Edge {
    fn default() -> Self {
        Self {
            kv: Arc::new(OriginKv::default()),
            records: Arc::new(SessionRecords::default()),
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
    pub fn check_target_host(&self, target: &PublishTarget) -> Result<(), HostRefused> {
        if target.is_loopback() || self.access.target_hosts.iter().any(|h| h == target.host()) {
            Ok(())
        } else {
            Err(HostRefused(target.host().to_owned()))
        }
    }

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
        self.sink().map(|s| s.target.clone())
    }

    fn sink(&self) -> Option<Arc<Sink>> {
        self.sink
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Set the publish target. The next sync sends it every view and
    /// every live session record.
    pub fn set_target(&self, target: PublishTarget) {
        // The write lock keeps a sign-in out until the new sink holds the
        // records.
        let mut slot = self.sink.write().unwrap_or_else(PoisonError::into_inner);
        let sink = Sink::new(target);
        let now = now_secs();
        // A delete that waits stays: the new target can hold the record.
        if let Some(old) = slot.as_ref() {
            for (key, expires_at) in old.live_deletes(now) {
                sink.queue(&key, None, expires_at);
            }
        }
        for (key, record) in self.records.live(now) {
            sink.queue(&key, Some(record.to_bytes()), record.expires_at);
        }
        *slot = Some(Arc::new(sink));
        drop(slot);
    }

    /// Store a record for a new session, and return its key. The target
    /// gets the record, and a delete of each record that the store drops,
    /// on the next sync.
    #[must_use]
    pub fn sign_in(&self, session_id: &str, record: &SessionRecord) -> SessionKey {
        let key = session::session_key(session_id);
        let sink = self.sink.read().unwrap_or_else(PoisonError::into_inner);
        let dropped = self.records.insert_expiring(&key, record, now_secs());
        if let Some(sink) = sink.as_ref() {
            for (gone, expires_at) in &dropped {
                sink.queue(gone, None, *expires_at);
            }
            sink.queue(&key, Some(record.to_bytes()), record.expires_at);
        }
        drop(sink);
        key
    }

    /// Remove the record of session `session_id`. Returns its key when there
    /// was one. The target gets the delete on the next sync.
    #[must_use]
    pub fn sign_out(&self, session_id: &str) -> Option<SessionKey> {
        let key = session::session_key(session_id);
        let sink = self.sink.read().unwrap_or_else(PoisonError::into_inner);
        let removed = self.records.take(&key);
        if let (Some(record), Some(sink)) = (&removed, sink.as_ref()) {
            sink.queue(&key, None, record.expires_at);
        }
        drop(sink);
        removed.map(|_| key)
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
    /// target. Each batch reads the value and its version when it is sent.
    /// Then send each session change that waits. Returns one report per
    /// batch sent.
    pub async fn sync(&self) -> Vec<PublishReport> {
        let Some(sink) = self.sink() else {
            return Vec::new();
        };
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
            let batch = PublishBatch {
                shard: Shard::of_station(&slug),
                version,
                entries: vec![PublishEntry::put(key.clone(), value)],
            };
            let report = send(&sink.target, &batch).await;
            if report.result.is_ok() {
                sink.mark(&key, version);
            }
            reports.push(report);
        }
        reports.extend(send_sessions(&sink, None).await);
        reports
    }

    /// Send each session change that waits, and nothing else. A change
    /// that fails waits for the next sync.
    pub async fn sync_sessions(&self) -> Vec<PublishReport> {
        match self.sink() {
            Some(sink) => send_sessions(&sink, None).await,
            None => Vec::new(),
        }
    }

    /// Send the session changes of `keys` that wait, and nothing else. A
    /// request sends only its own changes, so it does not wait for a long
    /// queue.
    pub async fn sync_session_keys(&self, keys: &[SessionKey]) -> Vec<PublishReport> {
        match self.sink() {
            Some(sink) => send_sessions(&sink, Some(keys)).await,
            None => Vec::new(),
        }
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

/// Drop session changes until at most [`MAX_PENDING_SESSIONS`] wait.
/// A change for a dead record goes first: the edge refuses a dead record
/// anyway. Then the change whose record dies first. Ties drop the oldest
/// change. Returns the number dropped.
fn trim(sessions: &mut BTreeMap<SessionKey, SessionChange>, now: u64) -> usize {
    let mut dropped = 0;
    while sessions.len() > MAX_PENDING_SESSIONS {
        let first = sessions
            .iter()
            .min_by_key(|(_, c)| (c.expires_at > now, c.expires_at, c.version))
            .map(|(k, _)| k.clone());
        let Some(key) = first else {
            break;
        };
        sessions.remove(&key);
        dropped += 1;
    }
    dropped
}

/// Send each session change of `sink` that waits, one key per batch,
/// with the version of the change. The edge store skips a change older
/// than the one it holds, so the order of the batches does not matter.
async fn send_sessions(sink: &Sink, keys: Option<&[SessionKey]>) -> Vec<PublishReport> {
    let Ok(shard) = Shard::new(SESSION_SHARD) else {
        return Vec::new();
    };
    let mut reports = Vec::new();
    for (key, change) in sink.pending(keys) {
        let entry = change.value.map_or_else(
            || PublishEntry::delete(key.as_str()),
            |value| PublishEntry::put(key.as_str(), value),
        );
        let batch = PublishBatch {
            shard: shard.clone(),
            version: change.version,
            entries: vec![entry],
        };
        let report = send(&sink.target, &batch).await;
        if report.result.is_ok() {
            sink.taken(&key, change.version);
        }
        reports.push(report);
    }
    reports
}

/// Sign `batch` now, send it to `target`, and log a failure.
async fn send(target: &PublishTarget, batch: &PublishBatch) -> PublishReport {
    let result = target
        .send(batch, now_secs())
        .await
        .map_err(|e: PublishError| e.to_string());
    if let Err(err) = &result {
        tracing::warn!(shard = %batch.shard, %err, "edge: the publish failed");
    }
    PublishReport {
        shard: batch.shard.to_string(),
        result,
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
