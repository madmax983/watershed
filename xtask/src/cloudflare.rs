//! Build the API-compatible Autumn capsule and a path-sharded Worker.

use basin::river::River;
use smop::{Context as _, Result, anyhow::ensure};
use std::fs;
use std::path::Path;
use std::process::Command;

/// Prepare a Wrangler bundle without deploying it or accessing credentials.
pub fn bundle(app: &str, out: &Path) -> Result<()> {
    ensure!(
        (1..=58).contains(&app.len())
            && !app.starts_with('-')
            && !app.ends_with('-')
            && app
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "--app must be a lowercase DNS label with room for the -edge suffix"
    );
    let origin = format!("https://{app}.fly.dev");
    let config = format!(
        "name = \"{app}-edge\"\nmain = \"entry.mjs\"\ncompatibility_date = \"2026-09-01\"\n\
         workers_dev = true\npreview_urls = false\n\n\
         [vars]\nORIGIN_URL = \"{origin}\"\n\n\
         [[durable_objects.bindings]]\nname = \"EDGE_STORE\"\nclass_name = \"AutumnEdgeStore\"\n\n\
         [[migrations]]\ntag = \"autumn-edge-store-v1\"\nnew_sqlite_classes = [\"AutumnEdgeStore\"]\n"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let target = root.join("target");
    let out = std::path::absolute(out)?;
    let config_path = out.join("wrangler.toml");
    if config_path.exists() {
        ensure!(
            fs::read_to_string(&config_path)? == config,
            "choose an empty --out or reuse its existing app"
        );
    }
    // Autumn bakes the asset URL map into the capsule for the HTML routes.
    let status = Command::new("autumn")
        .current_dir(root.join("crates/watershed-estuary"))
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "--debug", "--edge"])
        .status()
        .context("run `autumn 0.12.0 build --debug --edge`")?;
    ensure!(status.success(), "capsule build returned {status}");

    fs::create_dir_all(&out)?;
    fs::write(&config_path, config)?;
    let status = Command::new("autumn")
        .args([
            "edge",
            "bundle",
            "--target",
            "cloudflare",
            "--store",
            "durable-object",
            "--shard",
            "single",
            "--no-probe",
            "--origin",
            &origin,
            "--capsule",
        ])
        .arg(target.join("wasm32-wasip1/release/edge-capsule.wasm"))
        .arg("--out")
        .arg(&out)
        .status()
        .context("run `autumn 0.12.0 edge bundle`")?;
    ensure!(status.success(), "Autumn edge bundle returned {status}");

    fs::write(out.join("entry.mjs"), include_str!("cloudflare/entry.mjs"))?;
    fs::write(
        out.join("routes.mjs"),
        include_str!("cloudflare/routes.mjs"),
    )?;
    let station_names = River::watershed()
        .stations()
        .iter()
        .map(|station| format!("\"{}\"", station.slug))
        .collect::<Vec<_>>()
        .join(", ");
    fs::write(
        out.join("stations.mjs"),
        format!("export const stations = new Set([{station_names}]);\n"),
    )?;
    println!("Cloudflare bundle in {}", out.display());
    Ok(())
}
