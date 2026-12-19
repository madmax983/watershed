//! Workspace automation for Watershed.

#[cfg(unix)]
mod fly;

use smop::Result;
use smop::cli::{Parser, Subcommand, clap};

#[derive(Parser)]
#[command(bin_name = "cargo xtask", about = "Watershed workspace tasks")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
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
        #[cfg(unix)]
        Task::FlyConsole { app, port } => fly::console(&app, port),
        #[cfg(not(unix))]
        Task::FlyConsole { .. } => smop::anyhow::bail!("fly-console requires macOS or Linux"),
    }
}
