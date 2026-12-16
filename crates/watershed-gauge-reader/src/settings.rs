//! Settings of the gauge reader process, from the environment.

/// The variable that holds the origin of the sign-off pages.
pub const PUBLIC_URL_VAR: &str = "WATERSHED_GAUGE_PUBLIC_URL";

/// The origin of the sign-off pages when the variable is not set.
pub const DEFAULT_PUBLIC_URL: &str = "http://localhost:3000";

/// Why the settings are not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// The public URL is not an `http` or `https` origin.
    #[error("{PUBLIC_URL_VAR} must start with http:// or https://, not {0:?}")]
    PublicUrl(String),
}

/// Settings of one gauge reader process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The origin of the sign-off pages, with no `/` at the end.
    pub public_url: String,
}

impl Settings {
    /// Make settings from a public URL.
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
            })
        } else {
            Err(SettingsError::PublicUrl(public_url.to_owned()))
        }
    }

    /// Read the settings from the environment.
    ///
    /// # Errors
    ///
    /// [`SettingsError::PublicUrl`] when the variable is not a valid URL.
    pub fn from_env() -> Result<Self, SettingsError> {
        let url = std::env::var(PUBLIC_URL_VAR).unwrap_or_else(|_| DEFAULT_PUBLIC_URL.to_owned());
        Self::new(&url)
    }
}
