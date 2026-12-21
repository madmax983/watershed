//! The Watershed confluence: origin, console and supervisor.
//!
//! The confluence is the one process with a TCP listener. It starts every
//! station, reads each one over iroh with a checked wire client, and shows
//! the basin on the console.

pub mod console;
pub mod drought;
pub mod edge;
pub mod gauges;
pub mod named;
pub mod overlay;
pub mod plan;
pub mod river_sketches;
pub mod supervisor;

use std::sync::Arc;

use autumn_web::app::AppBuilder;
use autumn_web::config::{AutumnConfig, ConfigError, ConfigLoader};
use autumn_web::prelude::*;
use autumn_web::reexports::axum;

use crate::console::Console;
use crate::overlay::{OverlayEnv, OverlayLoader};
use crate::supervisor::Supervisor;

/// Why the confluence app cannot be built.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// The plan has no `confluence` member.
    #[error("the plan has no confluence")]
    NoConfluence,
}

/// The confluence config: Autumn's usual layers through an
/// [`OverlayEnv`], with CORS off in every profile and the plan's
/// `[http.client.base_urls]` ([`named`]).
///
/// The `dev` profile allows each origin (`*`). Then any web page could read
/// the console API. The console and the edge pages need no cross-origin
/// reads, so the confluence allows none.
#[derive(Debug, Clone, Default)]
pub struct ConfluenceLoader {
    inner: OverlayLoader,
    base_urls: std::collections::BTreeMap<String, String>,
}

impl ConfluenceLoader {
    /// A loader that reads `env`.
    #[must_use]
    pub const fn new(env: OverlayEnv) -> Self {
        Self {
            inner: OverlayLoader::new(env),
            base_urls: std::collections::BTreeMap::new(),
        }
    }

    /// Add these aliases to `[http.client.base_urls]`.
    #[must_use]
    pub fn with_base_urls(mut self, urls: std::collections::BTreeMap<String, String>) -> Self {
        self.base_urls = urls;
        self
    }
}

impl ConfigLoader for ConfluenceLoader {
    async fn load(&self) -> Result<AutumnConfig, ConfigError> {
        let mut config = self.inner.load().await?;
        config.cors.allowed_origins.clear();
        named::add_base_urls(&mut config, &self.base_urls);
        Ok(config)
    }
}

/// Write the Watershed assets into Autumn's `static/` directory.
///
/// Autumn serves `/static/*` from `<AUTUMN_MANIFEST_DIR>/static`, or from
/// `static/` under this crate in a cargo build. The files come from
/// `watershed-ui`, so the UI crate stays the one source.
///
/// # Errors
///
/// Returns an error if a file cannot be written.
pub fn write_static_files() -> std::io::Result<std::path::PathBuf> {
    let base = std::env::var("AUTUMN_MANIFEST_DIR").map_or_else(
        |_| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        Into::into,
    );
    let dir = base.join("static");
    for path in [
        watershed_ui::TOKENS_CSS_PATH,
        watershed_ui::WATERSHED_CSS_PATH,
        watershed_ui::CONSOLE_JS_PATH,
    ] {
        let Some(bytes) = watershed_ui::asset(path) else {
            continue;
        };
        let file = dir.join(path.trim_start_matches("/static/"));
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::read(&file).ok().as_deref() != Some(bytes) {
            std::fs::write(&file, bytes)?;
        }
    }
    Ok(dir)
}

/// Build the confluence app for the basin that `supervisor` runs, with the
/// edge state `edge`.
///
/// The control routes answer only a local caller ([`edge::local`]).
///
/// # Errors
///
/// [`AppError::NoConfluence`] if the plan has no confluence member.
pub fn app(supervisor: Arc<Supervisor>, edge: &edge::Edge) -> Result<AppBuilder, AppError> {
    app_with_origin_access(supervisor, edge, edge::local::OriginAccess::default())
}

/// Build the app with an explicit reader origin access policy.
///
/// # Errors
/// [`AppError::NoConfluence`] if the plan has no confluence member.
pub fn app_with_origin_access(
    supervisor: Arc<Supervisor>,
    edge: &edge::Edge,
    access: edge::local::OriginAccess,
) -> Result<AppBuilder, AppError> {
    let plan = supervisor.plan().clone();
    let me = plan.member("confluence").ok_or(AppError::NoConfluence)?;
    let loader =
        ConfluenceLoader::new(OverlayEnv::new(plan.env_for(me))).with_base_urls(plan.base_urls());
    let link = Arc::clone(&supervisor);
    let console = Console::new(supervisor, basin::river::River::watershed());
    let app = edge::mount(autumn_web::app(), edge);
    Ok(app
        .with_config_loader(loader)
        .layer(axum::middleware::from_fn_with_state(
            access,
            edge::local::protect_origin,
        ))
        .routes(routes![
            console::index,
            console::console_index,
            console::console_map,
            console::console_action,
            console::console_stranger,
            console::console_rain,
            console::api_basin,
            console::api_dial,
            console::api_plan,
            drought::console_coverage,
            drought::console_flood,
            drought::console_takeover,
            drought::console_giveback,
            drought::api_coverage,
            named::api_whoami,
            river_sketches::api_sketches,
            river_sketches::api_sketch_readings,
            river_sketches::console_sketches
        ])
        .state_initializer(move |state| {
            state.insert_extension(console);
            state.insert_extension(drought::Drought::default());
        })
        .on_startup(move |state| {
            // The supervisor calls stations through this app's iroh endpoint.
            link.link(state.clone());
            async move {
                tokio::spawn(console::poll_forever(state));
                Ok(())
            }
        })
        .on_startup(|state| async move {
            tokio::spawn(edge::refresh_forever(state));
            Ok(())
        })
        .on_startup(|state| async move {
            tokio::spawn(edge::sync_forever(state));
            Ok(())
        }))
}
