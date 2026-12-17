//! Reader sessions for both lanes (changelog entry 33, ADR-0006).
//!
//! A sign-in puts the reader, the role, the shard and an expiry in
//! Autumn's session store. With a publish target, the plugin's
//! `EdgeSessionStore` publishes the record on save and a tombstone for the
//! old id on rotation, when the target can hold a live record of it. The
//! confluence has no sign-out route. Each publish waits at most
//! [`SESSION_PUBLISH_TIMEOUT`]. The key is
//! `session:<hex SHA-256 of the id>`, so the edge store holds no live
//! credential. The origin reads claims from the same store, with the JS
//! host's rules.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use autumn_plugin_cloudflare::EdgeSessionStore;
use autumn_web::edge::{EdgeIdentity, EdgeRole, EdgeUserId};
use autumn_web::edge_support::EdgeIdentityProvider;
use autumn_web::reexports::axum::http::{HeaderMap, header};
use autumn_web::session::{self, MemoryStore, SessionStore as _, SessionStoreError};

use super::target::EdgeTarget;

/// The session cookie that Autumn sets by default.
pub const SESSION_COOKIE: &str = "autumn.sid";
/// The longest session id the JS host reads.
pub const SESSION_ID_MAX_LEN: usize = 128;
/// The session key of the reader (`[auth].session_key`).
pub const USER_KEY: &str = "user_id";
/// The session key of the roles, a comma-separated list.
pub const ROLES_KEY: &str = "roles";
/// The session key of the edge shard of the record.
pub const SHARD_KEY: &str = "edge_shard";
/// The session key of the expiry of the claims, in Unix seconds.
pub const EXPIRES_KEY: &str = "edge_expires_at";
/// The shard that holds session records: the reader page lives on the
/// `me.` host.
pub const SESSION_SHARD: &str = "me";
/// The role of a signed-in reader.
pub const READER_ROLE: &str = "reader";
/// How long the claims of a sign-in live, at the origin and at the edge.
pub const SESSION_TTL: Duration = Duration::from_hours(1);
/// The longest time one session publish (a record or a tombstone) waits
/// for the edge host: one attempt, no retry. A sign-in that gives a new id
/// makes two publishes, so it waits at most twice this time.
pub const SESSION_PUBLISH_TIMEOUT: Duration = Duration::from_secs(5);

/// The session id in the request's session cookie.
///
/// The cookie is `<id>` or `<id>.<signature>`; the id is the part before the
/// first dot. `None` when the cookie is absent, set twice, or the id is not
/// 1 to 128 characters of `A-Z`, `a-z`, `0-9` and `-`. These are the JS
/// host's rules (`sessionCookieId`).
#[must_use]
pub fn cookie_session_id(headers: &HeaderMap) -> Option<String> {
    let mut found: Option<&str> = None;
    for value in headers.get_all(header::COOKIE) {
        let text = value.to_str().ok()?;
        for part in text.split(';') {
            let Some((name, value)) = part.split_once('=') else {
                continue;
            };
            if name.trim() != SESSION_COOKIE {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(value.trim());
        }
    }
    let raw = found?;
    let id = raw.split_once('.').map_or(raw, |(id, _)| id);
    let valid = (1..=SESSION_ID_MAX_LEN).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    valid.then(|| id.to_owned())
}

/// The claims in session `data` at `now` (Unix seconds): a reader, and an
/// expiry after `now`.
fn claims(data: &HashMap<String, String>, now: u64) -> Option<EdgeIdentity> {
    let user = data.get(USER_KEY).filter(|u| !u.is_empty())?;
    let expires_at: u64 = data.get(EXPIRES_KEY)?.parse().ok()?;
    if expires_at <= now {
        return None;
    }
    let roles = data
        .get(ROLES_KEY)
        .map(|roles| {
            roles
                .split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(EdgeRole::new)
                .collect()
        })
        .unwrap_or_default();
    Some(EdgeIdentity::new(EdgeUserId::new(user.clone()), roles))
}

/// What the edge can hold for one signed-in session.
#[derive(Debug, Clone)]
struct Held {
    /// The target of the last record publish. `None`: no target was set.
    target: Option<String>,
    /// The latest `expires_at` of that record, in Unix seconds.
    record_until: u64,
    /// The expiry of the claims at the origin.
    claims_until: u64,
}

impl Held {
    /// The time from which the origin has no claims and the edge has no
    /// live record.
    fn dead_at(&self) -> u64 {
        self.claims_until.max(self.record_until)
    }
}

/// The current target: its URL and the plugin's store for it.
#[derive(Debug, Clone)]
struct Link {
    url: String,
    store: EdgeSessionStore<MemoryStore>,
}

/// The confluence's session store.
///
/// It keeps sessions in memory. With a publish target it saves and
/// destroys through the plugin's `EdgeSessionStore`; with none it does not
/// publish. It sends a tombstone only when the current target can hold a
/// live record of the session. A save removes each session that has no
/// claims and no live record. Clones share the sessions and the target.
#[derive(Debug, Clone)]
pub struct SessionStore {
    inner: MemoryStore,
    link: Arc<RwLock<Option<Link>>>,
    held: Arc<Mutex<HashMap<String, Held>>>,
    clock: fn() -> u64,
}

impl Default for SessionStore {
    fn default() -> Self {
        Self {
            inner: MemoryStore::default(),
            link: Arc::default(),
            held: Arc::default(),
            clock: super::now_secs,
        }
    }
}

impl SessionStore {
    /// Publish to `target` from the next save on. Each publish makes one
    /// attempt and waits at most [`SESSION_PUBLISH_TIMEOUT`].
    pub fn set_target(&self, target: &EdgeTarget) {
        let store =
            EdgeSessionStore::new(self.inner.clone(), target.publisher().clone().attempts(1))
                .user_key(USER_KEY)
                .roles_key(ROLES_KEY)
                .tenant_key(SHARD_KEY)
                .ttl(SESSION_TTL);
        let link = Link {
            url: target.url().to_owned(),
            store,
        };
        *self.link.write().unwrap_or_else(PoisonError::into_inner) = Some(link);
    }

    fn link(&self) -> Option<Link> {
        self.link
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<String, Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The plugin's store when the current target can hold a live record
    /// of session `id` at `now`.
    fn live_record(&self, id: &str, now: u64) -> Option<EdgeSessionStore<MemoryStore>> {
        let link = self.link()?;
        let held = self.held().get(id).cloned()?;
        let live = held.target.as_deref() == Some(link.url.as_str()) && held.record_until > now;
        live.then_some(link.store)
    }

    /// Remove each session that has no claims and no live record at `now`.
    async fn purge(&self, now: u64) -> Result<(), SessionStoreError> {
        let dead: Vec<String> = {
            let mut held = self.held();
            let dead: Vec<String> = held
                .iter()
                .filter(|(_, h)| h.dead_at() <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &dead {
                held.remove(id);
            }
            dead
        };
        for id in dead {
            self.inner.destroy(&id).await?;
        }
        Ok(())
    }

    /// The claims of session `id` at `now`.
    ///
    /// # Errors
    ///
    /// The store error.
    pub async fn claims(
        &self,
        id: &str,
        now: u64,
    ) -> Result<Option<EdgeIdentity>, SessionStoreError> {
        let data = self.inner.load(id).await?;
        Ok(data.and_then(|data| claims(&data, now)))
    }
}

impl session::SessionStore for SessionStore {
    async fn load(&self, id: &str) -> Result<Option<HashMap<String, String>>, SessionStoreError> {
        self.inner.load(id).await
    }

    async fn save(&self, id: &str, data: HashMap<String, String>) -> Result<(), SessionStoreError> {
        let now = (self.clock)();
        self.purge(now).await?;
        if data.get(USER_KEY).is_none_or(String::is_empty) {
            // The plugin sends a tombstone when the session had a user.
            let result = match self.live_record(id, now) {
                Some(edge) => bounded(edge.save(id, data)).await,
                None => self.inner.save(id, data).await,
            };
            if result.is_ok() {
                self.held().remove(id);
            }
            return result;
        }
        let claims_until = data
            .get(EXPIRES_KEY)
            .and_then(|e| e.parse().ok())
            .unwrap_or(0);
        let Some(link) = self.link() else {
            self.inner.save(id, data).await?;
            let held = Held {
                target: None,
                record_until: 0,
                claims_until,
            };
            self.held().insert(id.to_owned(), held);
            return Ok(());
        };
        // The plugin's record expires at its time plus the TTL. Its time
        // is at most one second after `now`.
        let held = Held {
            target: Some(link.url),
            record_until: now.saturating_add(SESSION_TTL.as_secs() + 1),
            claims_until,
        };
        self.held().insert(id.to_owned(), held);
        let kept = data.clone();
        let publish = tokio::time::timeout(SESSION_PUBLISH_TIMEOUT, link.store.save(id, data));
        let Ok(result) = publish.await else {
            // A record publish failure is not an error: save the session
            // again (the plugin saved it before the publish) and go on.
            // The edge then sends this session to the origin.
            tracing::warn!("edge: the session record publish timed out");
            return self.inner.save(id, kept).await;
        };
        result
    }

    async fn destroy(&self, id: &str) -> Result<(), SessionStoreError> {
        let now = (self.clock)();
        let result = match self.live_record(id, now) {
            Some(edge) => bounded(edge.destroy(id)).await,
            None => self.inner.destroy(id).await,
        };
        if result.is_ok() {
            self.held().remove(id);
        }
        result
    }
}

/// `call`, or an error when it takes more than [`SESSION_PUBLISH_TIMEOUT`].
async fn bounded(
    call: impl Future<Output = Result<(), SessionStoreError>>,
) -> Result<(), SessionStoreError> {
    tokio::time::timeout(SESSION_PUBLISH_TIMEOUT, call)
        .await
        .unwrap_or_else(|_| Err(timed_out()))
}

/// A tombstone that did not finish in time. The session stays.
fn timed_out() -> SessionStoreError {
    SessionStoreError::backend(
        "edge session tombstone",
        "the edge host did not answer in time",
    )
}

/// The origin's identity source: the session cookie and a live session.
#[derive(Debug, Clone)]
pub struct SessionIdentity {
    store: SessionStore,
}

impl SessionIdentity {
    /// Read claims from `store`.
    #[must_use]
    pub const fn new(store: SessionStore) -> Self {
        Self { store }
    }
}

impl EdgeIdentityProvider for SessionIdentity {
    type Error = SessionStoreError;

    fn resolve(
        &self,
        request: &http::Request<autumn_web::reexports::axum::body::Body>,
    ) -> impl Future<Output = Result<Option<EdgeIdentity>, Self::Error>> + Send {
        let id = cookie_session_id(request.headers());
        let store = self.store.clone();
        async move {
            match id {
                Some(id) => store.claims(&id, super::now_secs()).await,
                None => Ok(None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "tests")]

    use std::collections::HashMap;

    use autumn_web::session::SessionStore as _;

    use super::{EXPIRES_KEY, SESSION_SHARD, SESSION_TTL, SHARD_KEY, SessionStore, USER_KEY};
    use crate::edge::target::EdgeTarget;

    /// A target on a closed loopback port: each publish fails at once.
    async fn closed_target() -> EdgeTarget {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        drop(listener);
        EdgeTarget::new(&format!("http://{addr}"), "edge-secret-0123456789").expect("target")
    }

    fn signed_in(expires_at: u64) -> HashMap<String, String> {
        HashMap::from([
            (USER_KEY.to_owned(), "hydrologist".to_owned()),
            (SHARD_KEY.to_owned(), SESSION_SHARD.to_owned()),
            (EXPIRES_KEY.to_owned(), expires_at.to_string()),
        ])
    }

    /// Two hours from now: the claims and the record have expired.
    fn later() -> u64 {
        crate::edge::now_secs() + 2 * SESSION_TTL.as_secs()
    }

    #[tokio::test]
    async fn a_session_with_a_dead_record_is_destroyed_with_no_tombstone() {
        let mut store = SessionStore::default();
        store.set_target(&closed_target().await);
        let now = crate::edge::now_secs();
        store
            .save("old", signed_in(now + SESSION_TTL.as_secs()))
            .await
            .expect("save");
        assert!(
            store.destroy("old").await.is_err(),
            "a live record: a tombstone"
        );

        store.clock = later;
        store.destroy("old").await.expect("no tombstone");
        assert_eq!(store.load("old").await.expect("load"), None);
    }

    #[tokio::test]
    async fn a_save_removes_each_session_with_no_claims_and_no_live_record() {
        let mut store = SessionStore::default();
        store.set_target(&closed_target().await);
        let now = crate::edge::now_secs();
        store
            .save("old", signed_in(now + SESSION_TTL.as_secs()))
            .await
            .expect("save");
        store
            .save("live", signed_in(later() + 60))
            .await
            .expect("save");

        store.clock = later;
        store
            .save("new", signed_in(later() + 60))
            .await
            .expect("save");
        assert_eq!(store.load("old").await.expect("load"), None);
        assert!(store.load("live").await.expect("load").is_some());
        assert!(store.load("new").await.expect("load").is_some());
    }
}
