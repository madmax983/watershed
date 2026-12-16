//! Autumn config for the confluence: the process environment, with the
//! plan's variables on top.
//!
//! The confluence makes its plan before Autumn boots, so it cannot set its
//! own environment (that is unsound on a threaded runtime). It gives Autumn
//! an [`Env`] that reads the plan first.

use std::collections::BTreeMap;
use std::env::VarError;

use autumn_web::config::{AutumnConfig, ConfigError, ConfigLoader, Env, OsEnv};

/// The process environment with fixed variables on top.
#[derive(Debug, Clone, Default)]
pub struct OverlayEnv {
    vars: BTreeMap<String, String>,
}

impl OverlayEnv {
    /// An overlay with these variables.
    #[must_use]
    pub fn new(vars: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            vars: vars.into_iter().collect(),
        }
    }
}

impl Env for OverlayEnv {
    fn var(&self, key: &str) -> Result<String, VarError> {
        self.vars
            .get(key)
            .cloned()
            .map_or_else(|| OsEnv.var(key), Ok)
    }
}

/// A [`ConfigLoader`] that loads Autumn's usual layers through an
/// [`OverlayEnv`].
#[derive(Debug, Clone, Default)]
pub struct OverlayLoader {
    env: OverlayEnv,
}

impl OverlayLoader {
    /// A loader that reads `env`.
    #[must_use]
    pub const fn new(env: OverlayEnv) -> Self {
        Self { env }
    }
}

impl ConfigLoader for OverlayLoader {
    async fn load(&self) -> Result<AutumnConfig, ConfigError> {
        AutumnConfig::load_with_env(&self.env)
    }
}
