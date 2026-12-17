//! Reader sessions for both lanes (changelog entry 33, ADR-0006).
//!
//! A sign-in puts the reader, the role, the shard and an expiry in
//! Autumn's session store. With a publish target, the plugin's
//! `EdgeSessionStore` publishes the record on save and a tombstone for the
//! old id on rotation. The confluence has no sign-out route. Each publish
//! waits at most [`SESSION_PUBLISH_TIMEOUT`]. The key is
//! `session:<hex SHA-256 of the id>`, so the edge store holds no live
//! credential. The origin reads claims from the same store, with the JS
//! host's rules.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use autumn_plugin_cloudflare::{EdgePublisher, EdgeSessionStore};
use autumn_web::edge::{EdgeIdentity, EdgeRole, EdgeUserId};
use autumn_web::edge_support::EdgeIdentityProvider;
use autumn_web::reexports::axum::http::{HeaderMap, header};
use autumn_web::session::{self, MemoryStore, SessionStore as _, SessionStoreError};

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
/// The longest time a sign-in waits for the edge host: one publish
/// attempt, no retry.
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

/// The confluence's session store.
///
/// It keeps sessions in memory. With a publish target it saves and
/// destroys through the plugin's `EdgeSessionStore`; with none it does not
/// publish. Clones share the sessions and the target.
#[derive(Debug, Clone, Default)]
pub struct SessionStore {
    inner: MemoryStore,
    edge: Arc<RwLock<Option<EdgeSessionStore<MemoryStore>>>>,
}

impl SessionStore {
    /// Publish to `publisher` from the next save on. Each publish makes
    /// one attempt, and a save or a destroy waits at most
    /// [`SESSION_PUBLISH_TIMEOUT`].
    pub fn set_publisher(&self, publisher: EdgePublisher) {
        let store = EdgeSessionStore::new(self.inner.clone(), publisher.attempts(1))
            .user_key(USER_KEY)
            .roles_key(ROLES_KEY)
            .tenant_key(SHARD_KEY)
            .ttl(SESSION_TTL);
        *self.edge.write().unwrap_or_else(PoisonError::into_inner) = Some(store);
    }

    fn edge(&self) -> Option<EdgeSessionStore<MemoryStore>> {
        self.edge
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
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
        let Some(edge) = self.edge() else {
            return self.inner.save(id, data).await;
        };
        let signed_in = data.get(USER_KEY).is_some_and(|u| !u.is_empty());
        let kept = signed_in.then(|| data.clone());
        match tokio::time::timeout(SESSION_PUBLISH_TIMEOUT, edge.save(id, data)).await {
            Ok(result) => result,
            // A record publish failure is not an error: save the session
            // again (the plugin saved it before the publish) and go on.
            // The edge then sends this session to the origin.
            Err(_) => match kept {
                Some(data) => {
                    tracing::warn!("edge: the session record publish timed out");
                    self.inner.save(id, data).await
                }
                None => Err(timed_out()),
            },
        }
    }

    async fn destroy(&self, id: &str) -> Result<(), SessionStoreError> {
        let Some(edge) = self.edge() else {
            return self.inner.destroy(id).await;
        };
        tokio::time::timeout(SESSION_PUBLISH_TIMEOUT, edge.destroy(id))
            .await
            .unwrap_or_else(|_| Err(timed_out()))
    }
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
