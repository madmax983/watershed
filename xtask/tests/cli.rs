//! Tests of the Watershed automation command line.

use smop::Result;
use std::process::Command;

#[test]
fn fly_console_lists_its_options() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["fly-console", "--help"])
        .output()?;
    assert!(output.status.success());
    let help = std::str::from_utf8(&output.stdout)?;
    assert!(help.contains("--app"));
    assert!(help.contains("--port"));
    Ok(())
}

#[test]
fn fly_console_rejects_an_invalid_port() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["fly-console", "--port", "65536"])
        .output()?;
    assert!(!output.status.success());
    assert!(std::str::from_utf8(&output.stderr)?.contains("--port"));
    Ok(())
}

#[test]
fn edge_bundle_lists_its_options() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["edge-bundle", "--help"])
        .output()?;
    assert!(output.status.success());
    let help = std::str::from_utf8(&output.stdout)?;
    assert!(help.contains("--out"));
    Ok(())
}
