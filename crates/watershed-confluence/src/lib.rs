//! The Watershed confluence: origin, console and supervisor.
//!
//! The confluence is the one process with a TCP listener. It starts every
//! station, reads each one over iroh with a checked wire client, and shows
//! the basin on the console.

pub mod console;
pub mod drought;
pub mod edge;
pub mod gauges;
pub mod overlay;
pub mod plan;
pub mod river_sketches;
pub mod supervisor;

use std::sync::Arc;

use autumn_web::app::AppBuilder;
use autumn_web::prelude::*;

use crate::console::Console;
use crate::overlay::{OverlayEnv, OverlayLoader};
use crate::supervisor::Supervisor;

/// Write the Watershed stylesheets into Autumn's `static/` directory.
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

/// Build the confluence app for the basin that `supervisor` runs.
///
/// # Errors
///
/// Returns an error if the plan has no confluence member.
pub fn app(supervisor: Arc<Supervisor>) -> anyhow::Result<AppBuilder> {
    let plan = supervisor.plan().clone();
    let me = plan
        .member("confluence")
        .ok_or_else(|| anyhow::anyhow!("the plan has no confluence"))?;
    let loader = OverlayLoader::new(OverlayEnv::new(plan.env_for(me)));
    let console = Console::new(supervisor, basin::river::River::watershed());
    let app = edge::mount(autumn_web::app(), &edge::Edge::default());
    Ok(app
        .with_config_loader(loader)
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
            river_sketches::api_sketches,
            river_sketches::api_sketch_readings,
            river_sketches::console_sketches
        ])
        .state_initializer(move |state| {
            state.insert_extension(console);
            state.insert_extension(drought::Drought::default());
        })
        .on_startup(|state| async move {
            tokio::spawn(console::poll_forever(state));
            Ok(())
        })
        .on_startup(|state| async move {
            tokio::spawn(edge::refresh_forever(state));
            Ok(())
        }))
}
