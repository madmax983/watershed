//! Settings of the gauge reader process, from the environment.
//!
//! With no caller or hydrologist set, the process starts, but it refuses
//! every tool call and every sign-off.

use crate::access::{AccessError, CallerId, HydrologistId, Secret, parse_entries};

/// The variable that holds the origin of the sign-off pages.
pub const PUBLIC_URL_VAR: &str = "WATERSHED_GAUGE_PUBLIC_URL";

/// The variable that holds the MCP callers: `name=token,name=token`.
pub const CALLERS_VAR: &str = "WATERSHED_GAUGE_CALLERS";

/// The variable that holds the hydrologists: `name=key,name=key`.
pub const HYDROLOGISTS_VAR: &str = "WATERSHED_GAUGE_HYDROLOGISTS";

/// The origin of the sign-off pages when the variable is not set.
pub const DEFAULT_PUBLIC_URL: &str = "http://localhost:3000";

/// Why the settings are not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// The public URL is not an `http` or `https` origin.
    #[error("{PUBLIC_URL_VAR} must start with http:// or https://, not {0:?}")]
    PublicUrl(String),
    /// The caller list is not valid.
    #[error("{CALLERS_VAR}: {0}")]
    Callers(AccessError),
    /// The hydrologist list is not valid.
    #[error("{HYDROLOGISTS_VAR}: {0}")]
    Hydrologists(AccessError),
    /// A caller token is also a desk key. Then the caller can sign off.
    #[error("the token of caller {0} is also a desk key")]
    SharedSecret(CallerId),
}

/// Settings of one gauge reader process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The origin of the sign-off pages, with no `/` at the end.
    pub public_url: String,
    /// The MCP callers and their bearer tokens.
    pub callers: Vec<(CallerId, Secret)>,
    /// The hydrologists and their desk keys.
    pub hydrologists: Vec<(HydrologistId, Secret)>,
}

impl Settings {
    /// Make settings from a public URL, with no callers and no
    /// hydrologists.
    ///
    /// # Errors
    ///
    /// [`SettingsError::PublicUrl`] when the URL is not `http` or `https`.
    pub fn new(public_url: &str) -> Result<Self, SettingsError> {
        let trimmed = public_url.trim().trim_end_matches('/');
        let has_host = |scheme: &str| trimmed.strip_prefix(scheme).is_some_and(|h| !h.is_empty());
        if has_host("http://") || has_host("https://") {
            Ok(Self {
                public_url: trimmed.to_owned(),
                callers: Vec::new(),
                hydrologists: Vec::new(),
            })
        } else {
            Err(SettingsError::PublicUrl(public_url.to_owned()))
        }
    }

    /// Set the callers from `name=token,name=token`.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Callers`] for a bad list, and
    /// [`SettingsError::SharedSecret`] when a token is also a desk key.
    pub fn with_callers(mut self, text: &str) -> Result<Self, SettingsError> {
        self.callers = parse_entries(text).map_err(SettingsError::Callers)?;
        self.check_apart()
    }

    /// Set the hydrologists from `name=key,name=key`.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Hydrologists`] for a bad list, and
    /// [`SettingsError::SharedSecret`] when a key is also a caller token.
    pub fn with_hydrologists(mut self, text: &str) -> Result<Self, SettingsError> {
        self.hydrologists = parse_entries(text).map_err(SettingsError::Hydrologists)?;
        self.check_apart()
    }

    fn check_apart(self) -> Result<Self, SettingsError> {
        let shared = self
            .callers
            .iter()
            .find(|(_, token)| self.hydrologists.iter().any(|(_, key)| key == token));
        match shared {
            Some((caller, _)) => Err(SettingsError::SharedSecret(caller.clone())),
            None => Ok(self),
        }
    }

    /// Read the settings from the environment.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] when a variable is not valid.
    pub fn from_env() -> Result<Self, SettingsError> {
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let url = std::env::var(PUBLIC_URL_VAR).unwrap_or_else(|_| DEFAULT_PUBLIC_URL.to_owned());
        Self::new(&url)?
            .with_callers(&var(CALLERS_VAR))?
            .with_hydrologists(&var(HYDROLOGISTS_VAR))
    }
}
