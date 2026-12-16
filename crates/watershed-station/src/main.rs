//! The station binary. The supervisor in the confluence starts it.

use watershed_station::settings::Settings;

#[autumn_web::main]
async fn main() {
    match Settings::from_env() {
        Ok(settings) => {
            if let Some(parent) = settings.parent {
                watershed_station::exit_with_parent(parent);
            }
            Box::pin(watershed_station::app(settings).run()).await;
        }
        Err(err) => {
            eprintln!("watershed-station: {err}");
            std::process::exit(2);
        }
    }
}
