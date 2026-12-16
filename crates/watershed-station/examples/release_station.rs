//! The station binary for the Act 6 release gate.
//!
//! It is the same app as `src/main.rs`. Cargo writes an example to
//! `target/debug/examples/`, so the canary build of it does not replace
//! `target/debug/watershed-station`, which the basin runs.

use watershed_station::settings::Settings;

#[autumn_web::main]
async fn main() {
    match Settings::from_env() {
        Ok(settings) => Box::pin(watershed_station::app(settings).run()).await,
        Err(err) => {
            eprintln!("release-station: {err}");
            std::process::exit(2);
        }
    }
}
