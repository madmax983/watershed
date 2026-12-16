//! Act 7: the gauge reader.
//!
//! `calibrate_gauge` is an MCP tool that asks before it acts. The first
//! call returns `InputRequired` with a form for the datum offset and a URL
//! for the sign-off. The retry reads the answers and the sealed state.
//! Autumn binds the sealed state to the caller, the tool, the arguments and
//! an expiry (invariant I-8, requirement R10).
//!
//! A caller needs a bearer token from `WATERSHED_GAUGE_CALLERS`. A sign-off
//! needs a desk key from `WATERSHED_GAUGE_HYDROLOGISTS`. The two lists are
//! apart, so the agent cannot sign off its own calibration.

pub mod access;
pub mod desk;
pub mod settings;
pub mod tools;

use autumn_web::AppState;
use autumn_web::Route;
use autumn_web::app::AppBuilder;
use autumn_web::prelude::*;

use crate::access::{Access, Keyring};
use crate::desk::GaugeDesk;
use crate::settings::Settings;

/// The path of the MCP endpoint.
pub const MCP_PATH: &str = "/mcp";

/// The routes of the gauge reader: two MCP tools and the sign-off pages.
#[must_use]
pub fn routes() -> Vec<Route> {
    routes![
        tools::calibrate_gauge,
        tools::read_gauge,
        tools::sign_off_start,
        tools::sign_off_page,
        tools::sign_off
    ]
}

/// A state initializer that installs the desk and the keyrings.
pub fn install(settings: &Settings) -> impl FnOnce(&AppState) + Send + 'static {
    let desk = GaugeDesk::new(settings.public_url.clone());
    let access = Access {
        callers: Keyring::new(&settings.callers),
        hydrologists: Keyring::new(&settings.hydrologists),
    };
    move |state| {
        state.insert_extension(desk);
        state.insert_extension(access);
    }
}

/// Build the gauge reader app. Autumn reads the rest of its config at
/// `run()`.
#[must_use]
pub fn app(settings: &Settings) -> AppBuilder {
    autumn_web::app()
        .routes(routes())
        .mount_mcp(MCP_PATH)
        .state_initializer(install(settings))
}
