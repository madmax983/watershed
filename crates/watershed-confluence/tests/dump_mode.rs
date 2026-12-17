//! A one-shot Autumn mode does not start the basin.
//!
//! `autumn routes audit` and `autumn build` run the app binary in a dump
//! mode. The binary must print and exit, with no station started.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Kills the child on drop.
struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The station logs. The supervisor opens one for each station it starts.
fn station_logs(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir.join("logs"))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_route_dump_starts_no_station() {
    let dir = tempfile::tempdir().expect("tempdir");
    let run = dir.path().join("run");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_watershed-confluence"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("AUTUMN_") {
            cmd.env_remove(key);
        }
    }
    let child = cmd
        .env("AUTUMN_DUMP_ROUTES", "1")
        .env("WATERSHED_RUN_DIR", &run)
        .env("WATERSHED_STATION_BIN", "/bin/false")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the confluence");
    let mut guard = Guard(child);
    let deadline = Instant::now() + Duration::from_mins(1);
    let status = loop {
        if let Some(status) = guard.0.try_wait().expect("wait") {
            break status;
        }
        assert!(Instant::now() < deadline, "the dump did not exit");
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut out = String::new();
    if let Some(mut stdout) = guard.0.stdout.take() {
        std::io::Read::read_to_string(&mut stdout, &mut out).expect("stdout");
    }
    assert!(status.success(), "the dump failed: {status}");
    assert!(out.contains("/api/basin"), "no route listing: {out}");
    let logs = station_logs(&run);
    assert!(logs.is_empty(), "stations started: {logs:?}");
}
