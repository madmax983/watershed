//! Station slugs.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The longest slug, in bytes.
pub const MAX_SLUG_LEN: usize = 32;

/// The name of a station. It is safe in a URL path, a subdomain and a key.
///
/// Rules: 1 to 32 bytes of `a-z`, `0-9` and `-`. It starts with a letter.
/// It has no hyphen at the end and no two hyphens together.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StationSlug(String);

/// Why a slug is not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SlugError {
    /// The length is not 1 to 32 bytes.
    #[error("a slug has 1 to {MAX_SLUG_LEN} bytes, not {0}")]
    Length(usize),
    /// The slug has a character that is not `a-z`, `0-9` or `-`.
    #[error("a slug cannot contain {0:?}")]
    Character(char),
    /// The slug does not start with a letter.
    #[error("a slug must start with a letter")]
    Start,
    /// The slug ends with a hyphen or has two hyphens together.
    #[error("a slug cannot end with '-' or contain '--'")]
    Hyphen,
}

impl StationSlug {
    /// Make a slug.
    ///
    /// # Errors
    ///
    /// Returns a [`SlugError`] when the text breaks a rule.
    pub fn new(s: impl Into<String>) -> Result<Self, SlugError> {
        let s = s.into();
        if s.is_empty() || s.len() > MAX_SLUG_LEN {
            return Err(SlugError::Length(s.len()));
        }
        if let Some(c) = s
            .chars()
            .find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-'))
        {
            return Err(SlugError::Character(c));
        }
        if !s.starts_with(|c: char| c.is_ascii_lowercase()) {
            return Err(SlugError::Start);
        }
        if s.ends_with('-') || s.contains("--") {
            return Err(SlugError::Hyphen);
        }
        Ok(Self(s))
    }

    /// The slug as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for StationSlug {
    type Error = SlugError;

    fn try_from(s: String) -> Result<Self, SlugError> {
        Self::new(s)
    }
}

impl From<StationSlug> for String {
    fn from(s: StationSlug) -> Self {
        s.0
    }
}

impl fmt::Display for StationSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
