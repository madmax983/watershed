//! `watershed-confluence`: start the whole basin with one command.
//!
//! Variables: `WATERSHED_RUN_DIR` (default `.watershed`) and
//! `WATERSHED_STATION_BIN` (default: `watershed-station` beside this binary).
//! Autumn reads `AUTUMN_SERVER__PORT` and its other usual variables.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use basin::river::River;
use watershed_confluence::plan::Plan;
use watershed_confluence::supervisor::Supervisor;

fn station_bin() -> anyhow::Result<PathBuf> {
    if let Ok(path) = std::env::var("WATERSHED_STATION_BIN") {
        return Ok(PathBuf::from(path));
    }
    let me = std::env::current_exe().context("find this binary")?;
    Ok(me.with_file_name("watershed-station"))
}

async fn run() -> anyhow::Result<()> {
    let run_dir = std::env::var("WATERSHED_RUN_DIR").unwrap_or_else(|_| ".watershed".to_owned());
    let run_dir = std::path::absolute(run_dir).context("run dir")?;
    let plan = Plan::create(&run_dir, &River::watershed()).context("make the plan")?;
    watershed_confluence::write_static_files().context("write static files")?;
    plan.write_env_files().context("write the env files")?;
    let supervisor = Arc::new(Supervisor::new(plan, station_bin()?));
    supervisor.start_basin().await.context("start the basin")?;
    let app = watershed_confluence::app(Arc::clone(&supervisor))?;
    Box::pin(app.run()).await;
    supervisor.stop_all().await;
    Ok(())
}

#[autumn_web::main]
async fn main() {
    if let Err(err) = Box::pin(run()).await {
        eprintln!("watershed-confluence: {err:#}");
        std::process::exit(1);
    }
}
