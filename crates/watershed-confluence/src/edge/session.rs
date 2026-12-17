//! Session records: the claims of a signed-in reader, for both lanes
//! (changelog entry 33).
//!
//! The origin writes a record when a reader signs in and publishes it to
//! the edge store. The key is `session:<hex SHA-256 of the session id>`, so
//! the store holds no live credential. The JS host (`--identity session`)
//! gives the capsule the claims of a live record. The origin reads the same
//! records with the same rules, so both lanes agree on who is signed in.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use autumn_web::edge::{EdgeIdentity, EdgeRole, EdgeUserId};
use autumn_web::edge_support::EdgeIdentityProvider;
use autumn_web::reexports::axum::http::{HeaderMap, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// The key prefix of a session record.
pub const SESSION_KEY_PREFIX: &str = "session:";
/// The session cookie that Autumn sets by default.
pub const SESSION_COOKIE: &str = "autumn.sid";
/// The longest session id the JS host reads.
pub const SESSION_ID_MAX_LEN: usize = 128;

/// The store key of one session record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionKey(String);

impl SessionKey {
    /// The key text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The store key of session `id`: the prefix and the hex SHA-256 of the id.
#[must_use]
pub fn session_key(id: &str) -> SessionKey {
    SessionKey(format!(
        "{SESSION_KEY_PREFIX}{}",
        hex::encode(Sha256::digest(id.as_bytes()))
    ))
}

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

/// The claims of one signed-in reader, as the JS host reads them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRecord {
    /// The reader.
    pub user_id: String,
    /// The reader's roles.
    pub roles: Vec<String>,
    /// When the record dies, in Unix seconds.
    pub expires_at: u64,
}

impl SessionRecord {
    /// A record for `user_id` that dies at `expires_at`.
    #[must_use]
    pub fn new(user_id: impl Into<String>, roles: Vec<String>, expires_at: u64) -> Self {
        Self {
            user_id: user_id.into(),
            roles,
            expires_at,
        }
    }

    /// The JSON the edge store holds.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        // Strings and a number always serialize.
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// The claims, when the record is live at `now` and names a reader.
    #[must_use]
    pub fn identity(&self, now: u64) -> Option<EdgeIdentity> {
        (!self.user_id.is_empty() && self.expires_at > now).then(|| {
            EdgeIdentity::new(
                EdgeUserId::new(self.user_id.clone()),
                self.roles.iter().map(EdgeRole::new).collect(),
            )
        })
    }
}

/// The most session records the origin keeps.
pub const MAX_SESSION_RECORDS: usize = 1_024;

/// The origin's session records, by key.
///
/// An insert drops each dead record. When the store is full, it also drops
/// the record that dies first.
#[derive(Debug, Default)]
pub struct SessionRecords {
    records: RwLock<BTreeMap<SessionKey, SessionRecord>>,
}

impl SessionRecords {
    /// Store `record` under `key`, now. Returns the keys of the records
    /// that the insert dropped.
    pub fn insert(&self, key: &SessionKey, record: &SessionRecord) -> Vec<SessionKey> {
        self.insert_at(key, record, crate::edge::now_secs())
    }

    /// Store `record` under `key` at `now` (Unix seconds). Returns the
    /// keys of the records that the insert dropped: dead ones, and the one
    /// that dies first when the store is full. A record that `key` held
    /// before is replaced, not dropped.
    pub fn insert_at(&self, key: &SessionKey, record: &SessionRecord, now: u64) -> Vec<SessionKey> {
        self.insert_expiring(key, record, now)
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    }

    /// [`Self::insert_at`], with the expiry of each dropped record.
    pub fn insert_expiring(
        &self,
        key: &SessionKey,
        record: &SessionRecord,
        now: u64,
    ) -> Vec<(SessionKey, u64)> {
        let mut records = self.records.write().unwrap_or_else(PoisonError::into_inner);
        let mut dropped: Vec<(SessionKey, u64)> = records
            .iter()
            .filter(|(k, r)| r.expires_at <= now && *k != key)
            .map(|(k, r)| (k.clone(), r.expires_at))
            .collect();
        records.retain(|_, r| r.expires_at > now);
        records.remove(key);
        while records.len() >= MAX_SESSION_RECORDS {
            let first = records
                .iter()
                .min_by_key(|(_, r)| r.expires_at)
                .map(|(k, r)| (k.clone(), r.expires_at));
            let Some((k, expires_at)) = first else {
                break;
            };
            records.remove(&k);
            dropped.push((k, expires_at));
        }
        records.insert(key.clone(), record.clone());
        drop(records);
        dropped
    }

    /// Each record that is live at `now`, by key.
    #[must_use]
    pub fn live(&self, now: u64) -> Vec<(SessionKey, SessionRecord)> {
        self.records
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, r)| r.expires_at > now)
            .map(|(k, r)| (k.clone(), r.clone()))
            .collect()
    }

    /// Remove the record under `key`. `true` when there was one.
    pub fn remove(&self, key: &SessionKey) -> bool {
        self.take(key).is_some()
    }

    /// Remove the record under `key` and return it.
    pub fn take(&self, key: &SessionKey) -> Option<SessionRecord> {
        self.records
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key)
    }

    /// The number of records.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// `true` when there is no record.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The claims of session `id` at `now`, when its record is live.
    #[must_use]
    pub fn identity(&self, id: &str, now: u64) -> Option<EdgeIdentity> {
        self.records
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&session_key(id))?
            .identity(now)
    }
}

/// The origin's identity source: the session cookie and a live record.
#[derive(Debug, Clone)]
pub struct RecordIdentity {
    records: Arc<SessionRecords>,
}

impl RecordIdentity {
    /// Read claims from `records`.
    #[must_use]
    pub const fn new(records: Arc<SessionRecords>) -> Self {
        Self { records }
    }
}

/// This source has no store to fail.
#[derive(Debug, thiserror::Error)]
#[error("the session records cannot fail")]
pub struct NeverFails;

impl EdgeIdentityProvider for RecordIdentity {
    type Error = NeverFails;

    fn resolve(
        &self,
        request: &http::Request<autumn_web::reexports::axum::body::Body>,
    ) -> impl Future<Output = Result<Option<EdgeIdentity>, Self::Error>> + Send {
        let identity = cookie_session_id(request.headers())
            .and_then(|id| self.records.identity(&id, crate::edge::now_secs()));
        std::future::ready(Ok(identity))
    }
}
