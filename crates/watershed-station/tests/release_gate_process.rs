//! Act 6 against the real station binary: the access log and the
//! application events have the shape that the Autumn CLI reads.
//!
//! The CLI's `canary verdict`, `slo check` and `slo replay` read the
//! `request served` lines. Each needs `timestamp`, and `route`, `status` and
//! `duration_ms` at the top level or under `fields`. `logs triage` reads the
//! WARN and ERROR events.

#![allow(clippy::expect_used, clippy::panic, reason = "test helpers")]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

const BIN: &str = env!("CARGO_BIN_EXE_watershed-station");

/// One station process with a Unix socket and a JSON log file.
struct Station {
    child: Child,
    socket: PathBuf,
    log: PathBuf,
    _dir: tempfile::TempDir,
}

impl Station {
    async fn start() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let socket = dir.path().join("station.sock");
        let log = dir.path().join("station.log");
        let child = Command::new(BIN)
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("WATERSHED_ROLE", "station")
            .env("WATERSHED_SLUG", "upper-ford")
            .env("WATERSHED_PARENT_PID", std::process::id().to_string())
            .env("AUTUMN_LOG__FORMAT", "Json")
            .env("AUTUMN_SERVER__UNIX_SOCKET", &socket)
            .stdout(Stdio::from(File::create(&log).expect("a log file")))
            .stderr(Stdio::null())
            .spawn()
            .expect("the station starts");
        let station = Self {
            child,
            socket,
            log,
            _dir: dir,
        };
        let deadline = Instant::now() + Duration::from_mins(1);
        let status = loop {
            if let Some(status) = station.request("GET", "/release", "").await {
                break status;
            }
            assert!(Instant::now() < deadline, "the station did not listen");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        // In a shared target directory another checkout can replace the
        // binary between the build and the test.
        assert_eq!(status, 200, "{BIN} has no release gate routes");
        station
    }

    /// One request. `None` if the socket does not answer.
    async fn request(&self, method: &str, path: &str, form: &str) -> Option<u16> {
        let mut stream = UnixStream::connect(&self.socket).await.ok()?;
        let head = if form.is_empty() {
            format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        } else {
            format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
                 Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
                form.len()
            )
        };
        stream.write_all(head.as_bytes()).await.ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.ok()?;
        answer.split(' ').nth(1)?.parse().ok()
    }

    /// Stop with SIGTERM, so the log is complete, and read the log lines.
    fn stop(mut self) -> Vec<Value> {
        let pid = self.child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &pid]).status();
        assert!(sent.is_ok_and(|s| s.success()), "SIGTERM was not sent");
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.child.try_wait().expect("wait").is_none() {
            if Instant::now() > deadline {
                let _ = self.child.kill();
                panic!("the station did not stop on SIGTERM");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        read_lines(&self.log)
    }
}

impl Drop for Station {
    /// A failed test must not leave the station running.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .expect("the log")
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn served(lines: &[Value]) -> Vec<&Value> {
    lines
        .iter()
        .filter(|l| l["fields"]["message"] == "request served")
        .collect()
}

fn events<'a>(lines: &'a [Value], level: &str, prefix: &str) -> Vec<&'a Value> {
    lines
        .iter()
        .filter(|l| {
            l["level"] == level
                && l["fields"]["message"]
                    .as_str()
                    .is_some_and(|m| m.starts_with(prefix))
        })
        .collect()
}

#[tokio::test]
async fn each_request_gives_one_access_line_that_the_cli_reads() {
    let station = Station::start().await;
    assert_eq!(station.request("GET", "/trend/5", "").await, Some(200));
    assert_eq!(station.request("GET", "/trend/0", "").await, Some(422));
    let form = "observer=obs-1&stage_cm=120";
    let posted = station.request("POST", "/gauge/readings", form).await;
    assert!(matches!(posted, Some(201 | 500)), "{posted:?}");
    let lines = station.stop();
    let served = served(&lines);
    // The probe `GET /release` calls are served too.
    let trend: Vec<_> = served
        .iter()
        .filter(|l| l["fields"]["route"] == "/trend/{window}")
        .collect();
    assert_eq!(trend.len(), 2, "{served:#?}");
    for line in &served {
        assert!(line["timestamp"].as_str().is_some_and(|t| t.ends_with('Z')));
        assert!(line["fields"]["status"].is_u64(), "{line}");
        assert!(line["fields"]["duration_ms"].is_f64(), "{line}");
        assert!(line["fields"]["method"].is_string(), "{line}");
    }
    let statuses: Vec<u64> = trend
        .iter()
        .filter_map(|l| l["fields"]["status"].as_u64())
        .collect();
    assert_eq!(statuses, [200, 422]);
}

#[tokio::test]
async fn a_window_out_of_range_writes_one_warning_with_its_number() {
    let station = Station::start().await;
    assert_eq!(station.request("GET", "/trend/4711", "").await, Some(422));
    let lines = station.stop();
    let warnings = events(&lines, "WARN", "trend: a window of");
    assert_eq!(warnings.len(), 1, "{lines:#?}");
    assert_eq!(
        warnings[0]["fields"]["message"],
        "trend: a window of 4711 readings is out of range"
    );
}

#[tokio::test]
async fn only_the_canary_warns_about_the_form_layout() {
    let station = Station::start().await;
    assert_eq!(
        station.request("GET", "/gauge?observer=obs-1", "").await,
        Some(200)
    );
    let lines = station.stop();
    let warnings = events(&lines, "WARN", "gauge form: the layout template is missing");
    let want = usize::from(cfg!(feature = "canary"));
    assert_eq!(warnings.len(), want, "{lines:#?}");
}
