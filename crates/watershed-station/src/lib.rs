//! One Watershed gauging station.
//!
//! A station is an Autumn app with no TCP listener. Peers reach it by its
//! iroh endpoint id only. It joins the basin cluster on the iroh transport
//! and sends its discharge downstream with a wire client.

// No panic in production code: a fault is a typed error.
#![warn(clippy::unreachable, clippy::panic)]

pub mod api;
pub mod canary;
pub mod core;
pub mod fleets;
pub mod hydro;
pub mod reading;
pub mod settings;
pub mod sketches;
pub mod store;

use autumn_web::app::AppBuilder;
use autumn_web::prelude::*;

use crate::api::Wiring;
use crate::core::StationCore;
use crate::fleets::{HydroLoops, Storage};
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
    let role = settings.role.clone();
    let hydro_root = settings.hydro_root.clone();
    let core = StationCore::new(settings.role);
    let wiring = Wiring {
        downstream: settings.downstream,
        ..Wiring::default()
    };
    let loops = HydroLoops::default();
    let stop = loops.clone();
    canary::mount(autumn_web::app())
        .routes(routes![
            api::level,
            api::report_flow,
            api::rain,
            api::basin,
            api::whoami,
            api::dial,
            api::coverage,
            sketches::sketches,
            sketches::record_readings
        ])
        .state_initializer(move |state| {
            state.insert_extension(core);
            state.insert_extension(wiring);
            state.insert_extension(Storage::default());
        })
        .on_startup(move |state| {
            let (role, hydro_root, loops) = (role.clone(), hydro_root.clone(), loops.clone());
            async move {
                fleets::start(&state, &role, hydro_root.as_deref(), &loops)
                    .await
                    .map_err(|e| {
                        tracing::error!(error = %e, "station: the fleets did not start");
                        AutumnError::internal_server_error_msg(e.to_string())
                    })
            }
        })
        .on_shutdown(move || {
            let stop = stop.clone();
            async move { stop.stop().await }
        })
}
