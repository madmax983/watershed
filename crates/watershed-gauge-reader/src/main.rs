//! The gauge reader binary: the MCP tool of Act 7 as a real process.

use watershed_gauge_reader::settings::Settings;

#[autumn_web::main]
async fn main() {
    match Settings::from_env() {
        Ok(settings) => Box::pin(watershed_gauge_reader::app(&settings).run()).await,
        Err(err) => {
            eprintln!("watershed-gauge-reader: {err}");
            std::process::exit(2);
        }
    }
}
