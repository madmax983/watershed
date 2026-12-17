//! The signed publish to the edge store (changelog entry 34).
//!
//! The JS host answers `POST /__autumn/edge/publish` on a Durable Object
//! store. It checks two headers: the time in Unix seconds, and
//! `v1=<hex HMAC-SHA256 of "<time>.<body>">` under `EDGE_PUBLISH_SECRET`.
//! Autumn has no Rust publisher, so the confluence signs here.

use std::fmt;

use base64::Engine as _;
use hmac::{Hmac, KeyInit as _, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

/// The path the edge host answers publishes on.
pub const PUBLISH_PATH: &str = "/__autumn/edge/publish";
/// The header with the publish time, in Unix seconds.
pub const TIMESTAMP_HEADER: &str = "x-autumn-edge-timestamp";
/// The header with the signature.
pub const SIGNATURE_HEADER: &str = "x-autumn-edge-signature";
/// How long one publish may take.
pub const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// The longest shard name, in bytes.
pub const SHARD_MAX_LEN: usize = 128;

/// One store of the edge: one Durable Object. A station page lives in the
/// shard of its station.
///
/// Rules: 1 to 128 bytes of `a-z`, `0-9`, `_` and `-`, and it starts with a
/// letter or a digit. The JS host checks the same rules.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(into = "String")]
pub struct Shard(String);

/// Why a shard name is not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ShardError {
    /// The length is not 1 to 128 bytes.
    #[error("a shard has 1 to {SHARD_MAX_LEN} bytes, not {0}")]
    Length(usize),
    /// A character is not `a-z`, `0-9`, `_` or `-`.
    #[error("a shard cannot contain {0:?}")]
    Character(char),
    /// The name starts with `_` or `-`.
    #[error("a shard starts with a letter or a digit")]
    Start,
}

impl Shard {
    /// Make a shard name.
    ///
    /// # Errors
    ///
    /// Returns a [`ShardError`] when the name breaks a rule.
    pub fn new(name: impl Into<String>) -> Result<Self, ShardError> {
        let name = name.into();
        if name.is_empty() || name.len() > SHARD_MAX_LEN {
            return Err(ShardError::Length(name.len()));
        }
        if let Some(c) = name
            .chars()
            .find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-')))
        {
            return Err(ShardError::Character(c));
        }
        if name.starts_with(['_', '-']) {
            return Err(ShardError::Start);
        }
        Ok(Self(name))
    }

    /// The shard of one station.
    #[must_use]
    pub fn of_station(slug: &basin::ids::StationSlug) -> Self {
        // A slug is `a-z`, `0-9` and `-`, starts with a letter and has at
        // most 32 bytes: it is always a valid shard.
        Self(slug.as_str().to_owned())
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Shard> for String {
    fn from(shard: Shard) -> Self {
        shard.0
    }
}

impl fmt::Display for Shard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One key of a publish. `None` deletes the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishEntry {
    /// The store key.
    pub key: String,
    /// The value, or `None` to delete.
    pub value: Option<Vec<u8>>,
}

impl PublishEntry {
    /// Write `value` under `key`.
    #[must_use]
    pub fn put(key: impl Into<String>, value: Vec<u8>) -> Self {
        Self {
            key: key.into(),
            value: Some(value),
        }
    }

    /// Delete `key`.
    #[must_use]
    pub fn delete(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: None,
        }
    }
}

/// The entry as the JS host reads it: the value in base64.
#[derive(Serialize)]
struct WireEntry<'a> {
    key: &'a str,
    value_b64: Option<String>,
}

/// The body as the JS host reads it.
#[derive(Serialize)]
struct WireBatch<'a> {
    shard: &'a Shard,
    version: u64,
    entries: Vec<WireEntry<'a>>,
}

/// Keys for one shard, all or nothing. The store skips an entry whose
/// stored version is newer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishBatch {
    /// The store.
    pub shard: Shard,
    /// The version of every entry.
    pub version: u64,
    /// The keys.
    pub entries: Vec<PublishEntry>,
}

impl PublishBatch {
    /// The JSON body.
    ///
    /// # Errors
    ///
    /// Returns the JSON error. For these types it does not occur.
    pub fn to_body(&self) -> Result<Vec<u8>, serde_json::Error> {
        let engine = base64::engine::general_purpose::STANDARD;
        serde_json::to_vec(&WireBatch {
            shard: &self.shard,
            version: self.version,
            entries: self
                .entries
                .iter()
                .map(|e| WireEntry {
                    key: &e.key,
                    value_b64: e.value.as_ref().map(|v| engine.encode(v)),
                })
                .collect(),
        })
    }
}

/// The signature header value: `v1=` and the hex HMAC-SHA256 of
/// `<timestamp>.<body>` under `secret`.
#[must_use]
pub fn signature(secret: &[u8], timestamp: u64, body: &[u8]) -> String {
    // HMAC takes a key of any length: `new_from_slice` cannot fail.
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret) else {
        return String::new();
    };
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!("v1={}", hex::encode(mac.finalize().into_bytes()))
}

/// A body and the two headers that sign it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedPublish {
    /// The JSON body.
    pub body: Vec<u8>,
    /// The time, in Unix seconds.
    pub timestamp: u64,
    /// The signature header value.
    pub signature: String,
}

/// Sign `batch` at `timestamp`.
///
/// # Errors
///
/// Returns the JSON error of [`PublishBatch::to_body`].
pub fn sign_batch(
    secret: &[u8],
    batch: &PublishBatch,
    timestamp: u64,
) -> Result<SignedPublish, serde_json::Error> {
    let body = batch.to_body()?;
    let signature = signature(secret, timestamp, &body);
    Ok(SignedPublish {
        body,
        timestamp,
        signature,
    })
}

/// What the store did with a publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct PublishReceipt {
    /// Entries written.
    pub written: u64,
    /// Entries skipped because the store has a newer version.
    pub stale: u64,
}

/// Why a publish failed.
#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    /// The target is not valid.
    #[error("bad publish target: {0}")]
    Target(String),
    /// The body did not encode.
    #[error("cannot encode the publish: {0}")]
    Encode(#[from] serde_json::Error),
    /// The edge did not answer.
    #[error("the edge did not answer: {0}")]
    Http(#[from] autumn_web::http::ClientError),
    /// The edge refused the publish.
    #[error("the edge refused the publish with {status}: {body}")]
    Refused {
        /// The status.
        status: u16,
        /// The body, for the log.
        body: String,
    },
}

/// Where the confluence publishes: an edge host and its secret.
#[derive(Clone)]
pub struct PublishTarget {
    base: String,
    host: String,
    secret: Vec<u8>,
    client: autumn_web::http::Client,
}

impl fmt::Debug for PublishTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The secret stays out of logs.
        f.debug_struct("PublishTarget")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl PublishTarget {
    /// A target at `base` (`http://host[:port]`) with `secret`.
    ///
    /// # Errors
    ///
    /// [`PublishError::Target`] for a URL that is not `http` or `https`,
    /// that has more than a scheme, a host and a port, or an empty secret.
    pub fn new(base: &str, secret: &str) -> Result<Self, PublishError> {
        let base = base.trim_end_matches('/');
        let host = base_host(base).ok_or_else(|| {
            PublishError::Target(format!("`{base}` is not http(s)://host[:port]"))
        })?;
        if secret.is_empty() {
            return Err(PublishError::Target("the secret is empty".into()));
        }
        Ok(Self {
            base: base.to_owned(),
            host,
            secret: secret.as_bytes().to_vec(),
            client: autumn_web::http::Client::with_timeout(SEND_TIMEOUT),
        })
    }

    /// The host, in lower case, with no brackets and no port.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// `true` when the host is `localhost` or a loopback address.
    #[must_use]
    pub fn is_loopback(&self) -> bool {
        self.host == "localhost"
            || self
                .host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.to_canonical().is_loopback())
    }

    /// The publish URL.
    #[must_use]
    pub fn url(&self) -> String {
        format!("{}{PUBLISH_PATH}", self.base)
    }

    /// Sign `batch` at `now` (Unix seconds) and post it.
    ///
    /// # Errors
    ///
    /// [`PublishError::Http`] when the edge does not answer,
    /// [`PublishError::Refused`] for a status other than 200.
    pub async fn send(
        &self,
        batch: &PublishBatch,
        now: u64,
    ) -> Result<PublishReceipt, PublishError> {
        let signed = sign_batch(&self.secret, batch, now)?;
        let answer = self
            .client
            .post(self.url())
            .header(TIMESTAMP_HEADER, signed.timestamp.to_string())
            .header(SIGNATURE_HEADER, signed.signature)
            .header("content-type", "application/json")
            .bytes_body(signed.body)
            .send()
            .await?;
        let status = answer.status().as_u16();
        let body = answer.bytes();
        if status != 200 {
            return Err(PublishError::Refused {
                status,
                body: String::from_utf8_lossy(&body).trim().to_owned(),
            });
        }
        Ok(serde_json::from_slice(&body)?)
    }
}

/// The host of `base` when it is `http(s)://host[:port]` and nothing more.
fn base_host(base: &str) -> Option<String> {
    let authority = base
        .strip_prefix("http://")
        .or_else(|| base.strip_prefix("https://"))?;
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let valid = !host.is_empty() && host.chars().all(|c| c.is_ascii_hexdigit() || c == ':');
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':')?),
        };
        (valid.then_some(host)?, port)
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        let valid = !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'));
        (valid.then_some(host)?, port)
    };
    if let Some(port) = port {
        port.parse::<u16>().ok()?;
    }
    Some(host.to_ascii_lowercase())
}
