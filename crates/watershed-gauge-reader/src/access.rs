//! Who may call the tools, and who may sign off.
//!
//! An MCP caller sends `Authorization: Bearer <token>`. A hydrologist types
//! a desk key into the sign-off form. The two sets of secrets are apart, so
//! an agent with a caller token cannot sign off its own calibration. No
//! credential rides on a cookie, so a cross-site page cannot use one.

use std::fmt;

use autumn_web::auth::{ApiTokenStore as _, InMemoryApiTokenStore};
use serde::{Deserialize, Serialize};

/// The fewest characters in a caller token or a desk key.
pub const MIN_SECRET_LEN: usize = 16;

/// The most characters in a caller or hydrologist name.
pub const MAX_NAME_LEN: usize = 32;

/// Why a list of names and secrets is not valid. No variant holds a
/// secret, so an error message cannot show one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccessError {
    /// The name is not 1 to 32 characters `a-z`, `0-9` or `-`.
    #[error("a name has 1 to {MAX_NAME_LEN} characters a-z, 0-9 or '-', not {0:?}")]
    Name(String),
    /// An entry is not `name=secret`. The value is the entry number, from 1.
    #[error("entry {0} does not have the form name=secret")]
    Entry(usize),
    /// The secret of this name is too short.
    #[error("the secret of {0} has fewer than {MIN_SECRET_LEN} characters")]
    ShortSecret(String),
    /// The list has this name or its secret two times.
    #[error("the list has {0} or its secret two times")]
    Duplicate(String),
}

fn valid_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_NAME_LEN
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The name of an MCP caller that holds a caller token.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CallerId(String);

/// The name of a hydrologist that holds a desk key.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HydrologistId(String);

macro_rules! name_id {
    ($id:ident) => {
        impl $id {
            /// Make a name.
            ///
            /// # Errors
            ///
            /// [`AccessError::Name`] when the text is not 1 to 32
            /// characters `a-z`, `0-9` or `-`.
            pub fn new(text: impl Into<String>) -> Result<Self, AccessError> {
                let text = text.into();
                if valid_name(&text) {
                    Ok(Self(text))
                } else {
                    Err(AccessError::Name(text))
                }
            }

            /// The name as text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $id {
            type Error = AccessError;

            fn try_from(text: String) -> Result<Self, AccessError> {
                Self::new(text)
            }
        }

        impl From<$id> for String {
            fn from(id: $id) -> Self {
                id.0
            }
        }

        impl AsRef<str> for $id {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $id {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

name_id!(CallerId);
name_id!(HydrologistId);

/// A caller token or a desk key. `Debug` does not show the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// The secret as text.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Read a list of `name=secret` entries, split by `,`. Blank text gives an
/// empty list.
///
/// # Errors
///
/// [`AccessError`] for a bad entry, a bad name, a short secret, or a name
/// or secret that is in the list two times.
pub fn parse_entries<Id>(text: &str) -> Result<Vec<(Id, Secret)>, AccessError>
where
    Id: TryFrom<String, Error = AccessError> + AsRef<str>,
{
    let mut out: Vec<(Id, Secret)> = Vec::new();
    for (index, entry) in text.split(',').map(str::trim).enumerate() {
        if entry.is_empty() {
            continue;
        }
        let (name, secret) = entry.split_once('=').ok_or(AccessError::Entry(index + 1))?;
        let id = Id::try_from(name.trim().to_owned())?;
        let secret = secret.trim();
        if secret.chars().count() < MIN_SECRET_LEN {
            return Err(AccessError::ShortSecret(id.as_ref().to_owned()));
        }
        if out
            .iter()
            .any(|(other, s)| other.as_ref() == id.as_ref() || s.expose() == secret)
        {
            return Err(AccessError::Duplicate(id.as_ref().to_owned()));
        }
        out.push((id, Secret(secret.to_owned())));
    }
    Ok(out)
}

/// The secrets of one kind of principal. Autumn's token store keeps only
/// a hash of each secret.
#[derive(Clone)]
pub struct Keyring<Id> {
    store: InMemoryApiTokenStore,
    marker: std::marker::PhantomData<fn() -> Id>,
}

impl<Id> fmt::Debug for Keyring<Id> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Keyring(..)")
    }
}

impl<Id> Keyring<Id>
where
    Id: TryFrom<String> + AsRef<str>,
{
    /// Make a keyring from names and secrets.
    #[must_use]
    pub fn new(entries: &[(Id, Secret)]) -> Self {
        let store = entries
            .iter()
            .fold(InMemoryApiTokenStore::default(), |store, (id, secret)| {
                store.with_token(secret.expose(), id.as_ref())
            });
        Self {
            store,
            marker: std::marker::PhantomData,
        }
    }

    /// The name that holds `secret`, if any.
    pub async fn verify(&self, secret: &str) -> Option<Id> {
        if secret.is_empty() {
            return None;
        }
        let principal = self.store.verify(secret).await.ok().flatten()?;
        Id::try_from(principal).ok()
    }
}

/// The two keyrings of the gauge reader. Install one in the app state.
#[derive(Debug, Clone)]
pub struct Access {
    /// The MCP callers and their bearer tokens.
    pub callers: Keyring<CallerId>,
    /// The hydrologists and their desk keys.
    pub hydrologists: Keyring<HydrologistId>,
}

/// The bearer token in an `Authorization` header value.
#[must_use]
pub fn bearer(header: &str) -> Option<&str> {
    let (scheme, token) = header.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}
