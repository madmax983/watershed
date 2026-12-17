//! Helpers for real-process tests: start the basin, speak HTTP, poll.

#![allow(dead_code, clippy::expect_used, clippy::panic, reason = "test helpers")]

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// How long a request waits for its answer.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a takeover or a giveback may take to answer: a graceful stop
/// of the standby (30 s), then a start and the rewire calls.
const HANDOVER_TIMEOUT: Duration = Duration::from_mins(1);

/// A running basin. Dropping it stops the confluence; stations follow.
pub struct Basin {
    child: Child,
    /// `127.0.0.1:<port>` of the confluence.
    pub addr: String,
    /// The run directory.
    pub dir: tempfile::TempDir,
}

/// The station binary next to the confluence binary, built for this tree.
///
/// Cargo does not build another package's binary for a test target, so
/// the helper always asks cargo. That is a no-op when the binary is up to
/// date, and it replaces a binary built with other features.
pub fn station_bin_path() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            let confluence = PathBuf::from(env!("CARGO_BIN_EXE_watershed-confluence"));
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let status = Command::new(cargo)
                .args([
                    "build",
                    "-p",
                    "watershed-station",
                    "--bin",
                    "watershed-station",
                ])
                .status()
                .expect("cargo build");
            assert!(status.success(), "the station binary did not build");
            confluence.with_file_name("watershed-station")
        })
        .clone()
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("free port")
}

impl Basin {
    /// Start the confluence, which starts every station.
    pub fn start() -> Self {
        Self::start_with(&station_bin_path())
    }

    /// Start the confluence with `station` as the station binary.
    pub fn start_with(station: &Path) -> Self {
        Self::start_with_env(station, &[])
    }

    /// Start the confluence with `station` as the station binary and the
    /// extra variables `vars`.
    pub fn start_with_env(station: &Path, vars: &[(&str, &str)]) -> Self {
        let basin = Self::spawn(station, vars);
        basin.wait_for("the console to answer", Duration::from_mins(1), |b| {
            b.get("/api/basin").0 == 200
        });
        basin
    }

    /// Start the confluence and do not wait for it.
    pub fn spawn(station: &Path, vars: &[(&str, &str)]) -> Self {
        let confluence = PathBuf::from(env!("CARGO_BIN_EXE_watershed-confluence"));
        let dir = tempfile::tempdir().expect("tempdir");
        let port = free_port();
        let log = std::fs::File::create(dir.path().join("confluence.log")).expect("log");
        let child = Command::new(&confluence)
            .env("WATERSHED_RUN_DIR", dir.path().join("run"))
            .env("WATERSHED_STATION_BIN", station)
            .env("AUTUMN_SERVER__PORT", port.to_string())
            .env("AUTUMN_SERVER__HOST", "127.0.0.1")
            .envs(vars.iter().copied())
            .stdout(log.try_clone().expect("log"))
            .stderr(log)
            .spawn()
            .expect("start the confluence");
        Self {
            child,
            addr: format!("127.0.0.1:{port}"),
            dir,
        }
    }

    /// Wait for the confluence to exit. Returns its exit status, or `None`
    /// if it still runs at `deadline`.
    pub fn wait_exit(&mut self, deadline: Duration) -> Option<std::process::ExitStatus> {
        let end = Instant::now() + deadline;
        while Instant::now() < end {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }

    /// Send one request with `headers`. Returns status, the head (in
    /// lower case) and the body.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, String, String) {
        let Ok(mut stream) = TcpStream::connect(&self.addr) else {
            return (0, String::new(), String::new());
        };
        let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
             Content-Length: {}\r\n",
            body.len()
        );
        for (name, value) in headers {
            for part in [name, ": ", value, "\r\n"] {
                req.push_str(part);
            }
        }
        req.push_str("\r\n");
        req.push_str(body);
        if stream.write_all(req.as_bytes()).is_err() {
            return (0, String::new(), String::new());
        }
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let text = String::from_utf8_lossy(&raw);
        let head = text
            .split_once("\r\n\r\n")
            .map_or_else(|| text.to_string(), |(h, _)| h.to_owned())
            .to_ascii_lowercase();
        let (status, body) = parse_response(&raw);
        (status, head, body)
    }

    /// The confluence log so far.
    #[allow(dead_code, reason = "not every test reads the log")]
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("confluence.log")).unwrap_or_default()
    }

    /// Send one request. Returns status and body.
    pub fn request(&self, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        self.request_within(method, path, body, READ_TIMEOUT)
    }

    /// POST a takeover or a giveback. A giveback stops the standby
    /// gracefully, so the read timeout is longer than its worst case.
    pub fn handover(&self, path: &str) -> (u16, String) {
        self.request_within("POST", path, None, HANDOVER_TIMEOUT)
    }

    /// Send one request; wait up to `read_timeout` for the answer.
    pub fn request_within(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
        read_timeout: Duration,
    ) -> (u16, String) {
        let Ok(mut stream) = TcpStream::connect(&self.addr) else {
            return (0, String::new());
        };
        let _ = stream.set_read_timeout(Some(read_timeout));
        let body = body.unwrap_or("");
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        if stream.write_all(req.as_bytes()).is_err() {
            return (0, String::new());
        }
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        parse_response(&raw)
    }

    /// GET a path.
    pub fn get(&self, path: &str) -> (u16, String) {
        self.request("GET", path, None)
    }

    /// POST a path.
    pub fn post(&self, path: &str, body: Option<&str>) -> (u16, String) {
        self.request("POST", path, body)
    }

    /// The `/api/basin` report.
    pub fn report(&self) -> serde_json::Value {
        let (status, body) = self.get("/api/basin");
        assert_eq!(status, 200, "{body}");
        serde_json::from_str(&body).expect("json")
    }

    /// Poll until `ok` holds. Panics with `what` after `deadline`.
    pub fn wait_for(&self, what: &str, deadline: Duration, ok: impl Fn(&Self) -> bool) {
        let end = Instant::now() + deadline;
        while Instant::now() < end {
            if ok(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        panic!(
            "timed out waiting for {what}; last report: {}",
            self.get("/api/basin").1
        );
    }

    /// The Unix socket of process `name`, from `/api/plan`.
    pub fn socket(&self, name: &str) -> PathBuf {
        let (status, body) = self.get("/api/plan");
        assert_eq!(status, 200, "{body}");
        let plan: serde_json::Value = serde_json::from_str(&body).expect("json");
        plan.as_array()
            .and_then(|all| all.iter().find(|p| p["name"] == name))
            .and_then(|p| p["socket"].as_str())
            .map(PathBuf::from)
            .expect("a process with a socket")
    }

    /// Send one request, wait until `started` holds, then close the
    /// connection before the answer. The server drops the handler then.
    pub fn hang_up_when(&self, method: &str, path: &str, started: impl Fn() -> bool) {
        let mut stream = TcpStream::connect(&self.addr).expect("connect");
        let req =
            format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n");
        stream.write_all(req.as_bytes()).expect("write");
        eventually(
            "the request to start its work",
            Duration::from_secs(30),
            started,
        );
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }

    /// The confluence's pid.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

fn dechunk(mut rest: &str) -> String {
    let mut out = String::new();
    while let Some((size, tail)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if n == 0 || tail.len() < n {
            break;
        }
        out.push_str(&tail[..n]);
        rest = tail[n..].trim_start_matches("\r\n");
    }
    out
}

impl Drop for Basin {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .stdout(Stdio::null())
            .status();
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One station process started by a test, reached over its Unix socket.
pub struct Station {
    child: Child,
    /// The Unix socket that replaces its TCP listener.
    pub socket: PathBuf,
}

impl Station {
    /// Start the station binary with `vars`. It serves on `socket`.
    pub fn start(socket: &Path, log: &Path, vars: &[(&str, String)]) -> Self {
        let bin = station_bin_path();
        let log = std::fs::File::create(log).expect("log");
        let mut cmd = Command::new(bin);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("AUTUMN_") {
                cmd.env_remove(key);
            }
        }
        let child = cmd
            .envs(vars.iter().map(|(k, v)| (*k, v.as_str())))
            .env("AUTUMN_SERVER__UNIX_SOCKET", socket)
            .stdout(log.try_clone().expect("log"))
            .stderr(log)
            .spawn()
            .expect("start a station");
        Self {
            child,
            socket: socket.to_owned(),
        }
    }

    /// Send one request over the Unix socket.
    pub fn request(&self, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        unix_request(&self.socket, method, path, body)
    }

    /// The station's `/basin` view.
    pub fn basin(&self) -> Option<serde_json::Value> {
        let (status, body) = self.request("GET", "/basin", None);
        (status == 200)
            .then(|| serde_json::from_str(&body).ok())
            .flatten()
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Poll `ok` until it holds or `deadline` passes.
pub fn eventually(what: &str, deadline: Duration, ok: impl Fn() -> bool) {
    let end = Instant::now() + deadline;
    while Instant::now() < end {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    panic!("timed out waiting for {what}");
}

/// A free loopback port (TCP).
pub fn port() -> u16 {
    free_port()
}

impl Station {
    /// Wait for the process to exit. Returns its exit status, or `None` if
    /// it still runs at `deadline`.
    pub fn wait_exit(&mut self, deadline: Duration) -> Option<std::process::ExitStatus> {
        let end = Instant::now() + deadline;
        while Instant::now() < end {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }
}

/// Send one request to a process over its Unix socket. Returns status and
/// body; status 0 when nothing answers.
pub fn unix_request(socket: &Path, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    use std::os::unix::net::UnixStream;
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return (0, String::new());
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let body = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return (0, String::new());
    }
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> (u16, String) {
    let text = String::from_utf8_lossy(raw).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map(|(head, rest)| {
            if head
                .to_ascii_lowercase()
                .contains("transfer-encoding: chunked")
            {
                dechunk(rest)
            } else {
                rest.to_owned()
            }
        })
        .unwrap_or_default();
    (status, body)
}

/// Check `ok` on every poll for all of `window`. Panics with `what` on the
/// first poll where it does not hold. Use it for a claim that something
/// does not happen.
pub fn holds_for(what: &str, window: Duration, ok: impl Fn() -> bool) {
    let end = Instant::now() + window;
    loop {
        assert!(ok(), "{what} stopped holding");
        if Instant::now() >= end {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A free loopback UDP port.
pub fn udp_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .expect("free UDP port")
}
