//! Station settings from `WATERSHED_*` environment variables.
//!
//! The supervisor sets these. Autumn reads its own `AUTUMN_*` variables.

use std::path::{Path, PathBuf};

use basin::ids::{SlugError, StationSlug};
use thiserror::Error;

use crate::core::Role;

/// Variable that names the role: `station`, `standby` or `stranger`.
pub const ROLE_VAR: &str = "WATERSHED_ROLE";
/// Variable that names the station. Required for the `station` role.
pub const SLUG_VAR: &str = "WATERSHED_SLUG";
/// Variable that holds the downstream `iroh://` URL. Absent at the mouth.
pub const DOWNSTREAM_VAR: &str = "WATERSHED_DOWNSTREAM";

/// Variable that holds the confluence's iroh endpoint id. Only that peer
/// can move the downstream at run time. Absent: no peer can.
pub const CONFLUENCE_VAR: &str = "WATERSHED_CONFLUENCE";

/// Variable that holds the root of the hydro fleet, an absolute path.
/// Absent: `hydro` beside the default fleet root.
pub const HYDRO_ROOT_VAR: &str = "WATERSHED_HYDRO_ROOT";

/// Variable that holds the supervisor's pid. The station exits when its
/// parent changes, so a crashed confluence leaves no orphan stations.
pub const PARENT_VAR: &str = "WATERSHED_PARENT_PID";

/// A settings error.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SettingsError {
    /// The role is not one of the three roles.
    #[error("{ROLE_VAR} must be station, standby or stranger, not {0:?}")]
    Role(String),
    /// A station has no name.
    #[error("{SLUG_VAR} is required for a station")]
    NoSlug,
    /// The station name is not valid.
    #[error("{SLUG_VAR} is not valid: {0}")]
    Slug(#[from] SlugError),
    /// The parent pid is not a number.
    #[error("{PARENT_VAR} must be a process id, not {0:?}")]
    Parent(String),
    /// The hydro root is not an absolute path.
    #[error("{HYDRO_ROOT_VAR} must be an absolute path, not {0:?}")]
    HydroRoot(String),
    /// The downstream URL is not an `iroh://` URL.
    #[error("{DOWNSTREAM_VAR} must start with iroh://, not {0:?}")]
    Downstream(String),
}

/// What one station process needs beyond Autumn's own config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// What this process does.
    pub role: Role,
    /// The downstream station, as `iroh://<id>@<ip:port>`.
    pub downstream: Option<String>,
    /// The confluence's iroh endpoint id. Only it can move the downstream.
    pub confluence: Option<String>,
    /// The supervisor's pid, if a supervisor started this process.
    pub parent: Option<u32>,
    /// The root of the hydro fleet. `None`: beside the default fleet root.
    pub hydro_root: Option<PathBuf>,
}

impl Settings {
    /// Read the settings through `var`.
    ///
    /// # Errors
    ///
    /// Returns a [`SettingsError`] for a bad role, name or URL.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Result<Self, SettingsError> {
        let role = match var(ROLE_VAR).as_deref().unwrap_or("station") {
            "station" => Role::Station {
                slug: StationSlug::new(var(SLUG_VAR).ok_or(SettingsError::NoSlug)?)?,
            },
            "standby" => Role::Standby,
            "stranger" => Role::Stranger,
            other => return Err(SettingsError::Role(other.to_owned())),
        };
        let downstream = var(DOWNSTREAM_VAR).filter(|s| !s.is_empty());
        if let Some(url) = &downstream
            && !url.starts_with("iroh://")
        {
            return Err(SettingsError::Downstream(url.clone()));
        }
        let confluence = var(CONFLUENCE_VAR).filter(|s| !s.is_empty());
        let parent = match var(PARENT_VAR).filter(|s| !s.is_empty()) {
            Some(pid) => Some(pid.parse().map_err(|_| SettingsError::Parent(pid))?),
            None => None,
        };
        let hydro_root = match var(HYDRO_ROOT_VAR).filter(|s| !s.is_empty()) {
            Some(root) if Path::new(&root).is_absolute() => Some(PathBuf::from(root)),
            Some(root) => return Err(SettingsError::HydroRoot(root)),
            None => None,
        };
        Ok(Self {
            role,
            downstream,
            confluence,
            parent,
            hydro_root,
        })
    }

    /// Read the settings from the process environment.
    ///
    /// # Errors
    ///
    /// Returns a [`SettingsError`] for a bad role, name or URL.
    pub fn from_env() -> Result<Self, SettingsError> {
        Self::from_vars(|k| std::env::var(k).ok())
    }
}
