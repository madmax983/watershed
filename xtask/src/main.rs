//! Workspace automation for Watershed.

mod cloudflare;
#[cfg(unix)]
mod fly;

use smop::Result;
use smop::cli::{Parser, Subcommand, clap};
use std::path::PathBuf;

#[derive(Parser)]
#[command(bin_name = "cargo xtask", about = "Watershed workspace tasks")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Build a Cloudflare Worker bundle for the named Fly app.
    EdgeBundle {
        /// The Fly origin app. The Worker name adds an `-edge` suffix.
        #[arg(long, default_value = "watershed-demo")]
        app: String,
        /// The directory for the generated bundle and Wrangler configuration.
        #[arg(long, default_value = "target/cloudflare-edge")]
        out: PathBuf,
    },
    /// Open an SSH tunnel to the private console.
    FlyConsole {
        /// The Fly app to connect to.
        #[arg(long, default_value = "watershed-demo")]
        app: String,
        /// The local port to listen on.
        #[arg(long, default_value_t = 3300)]
        port: u16,
    },
}

fn main() -> Result<()> {
    match Cli::parse().task {
        Task::EdgeBundle { app, out } => cloudflare::bundle(&app, &out),
        #[cfg(unix)]
        Task::FlyConsole { app, port } => fly::console(&app, port),
        #[cfg(not(unix))]
        Task::FlyConsole { .. } => smop::anyhow::bail!("fly-console requires macOS or Linux"),
    }
}
