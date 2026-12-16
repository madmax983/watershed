//! Act 7: the gauge reader.
//!
//! `calibrate_gauge` is an MCP tool that asks before it acts. The first
//! call returns `InputRequired` with a form for the datum offset and a URL
//! for the sign-off. The retry reads the answers and the sealed state.
//! Autumn binds the sealed state to the caller, the tool, the arguments and
//! an expiry (invariant I-8, requirement R10).

pub mod desk;
pub mod settings;
pub mod tools;

use autumn_web::Route;
use autumn_web::app::AppBuilder;
use autumn_web::prelude::*;

use crate::desk::GaugeDesk;
use crate::settings::Settings;

/// The path of the MCP endpoint.
pub const MCP_PATH: &str = "/mcp";

/// The routes of the gauge reader: two MCP tools and the sign-off page.
#[must_use]
pub fn routes() -> Vec<Route> {
    routes![
        tools::calibrate_gauge,
        tools::read_gauge,
        tools::sign_off_page,
        tools::sign_off
    ]
}

/// Build the gauge reader app. Autumn reads the rest of its config at
/// `run()`.
#[must_use]
pub fn app(settings: Settings) -> AppBuilder {
    let desk = GaugeDesk::new(settings.public_url);
    autumn_web::app()
        .routes(routes())
        .mount_mcp(MCP_PATH)
        .state_initializer(move |state| state.insert_extension(desk))
}
