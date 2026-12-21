//! `watershed-confluence`: start the whole basin with one command.
//!
//! Variables: `WATERSHED_RUN_DIR` (default `.watershed`),
//! `WATERSHED_STATION_BIN` (default: `watershed-station` beside this binary)
//! and `WATERSHED_EDGE_HOSTS` (publish target hosts beside loopback, comma
//! separated). `AUTUMN_EDGE_PUBLISH_URL` and `AUTUMN_EDGE_PUBLISH_SECRET`
//! set a publish target at start; its host must be loopback or listed.
//! `WATERSHED_EDGE_ORIGIN_LOCK=1` requires `WATERSHED_EDGE_ORIGIN_SECRET`
//! for proxied reader requests.
//! `WATERSHED_PACING=shared-cpu` slows background polls and cluster pushes.
//! Autumn reads `AUTUMN_SERVER__PORT` and its other usual variables.
//!
//! The reader password and the admin token are in
//! `<run dir>/edge-seed.json`. The first start makes the file.
//!
//! A one-shot Autumn mode (`autumn routes`, `autumn build`) starts no
//! station. It still makes the run directory.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use autumn_plugin_cloudflare::EdgePublisher;
use basin::river::River;
use watershed_confluence::edge::Edge;
use watershed_confluence::edge::local::OriginAccess;
use watershed_confluence::edge::seed::{SEED_FILE, Seed};
use watershed_confluence::edge::target::EdgeTarget;
use watershed_confluence::plan::{Pacing, Plan};
use watershed_confluence::supervisor::Supervisor;

fn station_bin() -> anyhow::Result<PathBuf> {
    if let Ok(path) = std::env::var("WATERSHED_STATION_BIN") {
        return Ok(PathBuf::from(path));
    }
    let me = std::env::current_exe().context("find this binary")?;
    Ok(me.with_file_name("watershed-station"))
}

/// The edge state: the seeded account, the admin token, the extra publish
/// target hosts and the start target, if one is set.
fn edge(run_dir: &std::path::Path) -> anyhow::Result<Edge> {
    let seed = Seed::load_or_create(&run_dir.join(SEED_FILE)).context("the edge seed")?;
    let hosts = std::env::var("WATERSHED_EDGE_HOSTS").unwrap_or_default();
    let hosts = hosts
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let edge = Edge::default()
        .with_account(seed.account())
        .with_admin(seed.admin())
        .with_target_hosts(hosts);
    if let Ok(url) = std::env::var("AUTUMN_EDGE_PUBLISH_URL") {
        let publisher = EdgePublisher::from_env().context("the edge publish target")?;
        let target =
            EdgeTarget::from_publisher(&url, publisher).context("AUTUMN_EDGE_PUBLISH_URL")?;
        edge.set_checked_target(target)
            .context("AUTUMN_EDGE_PUBLISH_URL: add the host to WATERSHED_EDGE_HOSTS")?;
    }
    Ok(edge)
}

async fn run() -> anyhow::Result<()> {
    let origin_access = if std::env::var("WATERSHED_EDGE_ORIGIN_LOCK").as_deref() == Ok("1") {
        let secret = std::env::var("WATERSHED_EDGE_ORIGIN_SECRET")
            .context("WATERSHED_EDGE_ORIGIN_LOCK requires WATERSHED_EDGE_ORIGIN_SECRET")?;
        anyhow::ensure!(
            secret.len() >= 32,
            "the origin secret must be at least 32 bytes"
        );
        OriginAccess::locked(&secret)
    } else {
        OriginAccess::default()
    };
    let run_dir = std::env::var("WATERSHED_RUN_DIR").unwrap_or_else(|_| ".watershed".to_owned());
    let run_dir = std::path::absolute(run_dir).context("run dir")?;
    let pacing = match std::env::var("WATERSHED_PACING").as_deref() {
        Ok("local") | Err(std::env::VarError::NotPresent) => Pacing::Local,
        Ok("shared-cpu") => Pacing::SharedCpu,
        _ => anyhow::bail!("WATERSHED_PACING must be local or shared-cpu"),
    };
    let plan =
        Plan::create_with_pacing(&run_dir, &River::watershed(), pacing).context("make the plan")?;
    let edge = edge(&run_dir)?;
    watershed_confluence::write_static_files().context("write static files")?;
    plan.write_env_files().context("write the env files")?;
    let supervisor = Arc::new(Supervisor::new(plan, station_bin()?));
    // Start the stations in a startup hook. A one-shot mode (a route dump,
    // `autumn build`) exits before the hooks run, so it starts no station.
    let starter = Arc::clone(&supervisor);
    let app = watershed_confluence::app_with_origin_access(
        Arc::clone(&supervisor),
        &edge,
        origin_access,
    )?
    .on_startup(move |_| {
        let starter = Arc::clone(&starter);
        async move {
            starter
                .start_basin()
                .await
                .map_err(autumn_web::AutumnError::internal_server_error)
        }
    });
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
