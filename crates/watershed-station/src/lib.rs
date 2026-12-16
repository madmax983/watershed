//! One Watershed gauging station.
//!
//! A station is an Autumn app with no TCP listener. Peers reach it by its
//! iroh endpoint id only. It joins the basin cluster on the iroh transport
//! and sends its discharge downstream with a wire client.

pub mod api;
pub mod core;
pub mod settings;
pub mod sketches;

use autumn_web::app::AppBuilder;
use autumn_web::prelude::*;

use crate::api::Wiring;
use crate::core::StationCore;
use crate::settings::Settings;

/// Exit when the parent process is gone.
///
/// A process whose parent dies is given a new parent, so a change of
/// parent pid means the supervisor is gone.
pub fn exit_with_parent(parent: u32) {
    #[cfg(unix)]
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(500));
        loop {
            tick.tick().await;
            if std::os::unix::process::parent_id() != parent {
                tracing::warn!(parent, "station: the supervisor is gone; exiting");
                std::process::exit(0);
            }
        }
    });
    #[cfg(not(unix))]
    let _ = parent;
}

/// Build the station app. Autumn reads the rest of its config at `run()`.
#[must_use]
pub fn app(settings: Settings) -> AppBuilder {
    let core = StationCore::new(settings.role);
    let wiring = Wiring {
        downstream: settings.downstream,
        ..Wiring::default()
    };
    autumn_web::app()
        .routes(routes![
            api::level,
            api::report_flow,
            api::rain,
            api::basin,
            api::whoami,
            api::dial,
            sketches::sketches,
            sketches::record_readings
        ])
        .state_initializer(move |state| {
            state.insert_extension(core);
            state.insert_extension(wiring);
        })
}
