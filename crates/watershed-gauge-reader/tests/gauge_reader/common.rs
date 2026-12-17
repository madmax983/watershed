//! Real-process helpers: start the gauge reader binary, speak HTTP/1.1,
//! poll with a deadline.

#![allow(dead_code, clippy::expect_used, reason = "test helpers")]

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The caller token of Ada, an MCP caller.
pub const ADA_TOKEN: &str = "ada-caller-token-0001";
/// The caller token of Mallory, another MCP caller.
pub const MALLORY_TOKEN: &str = "mallory-caller-token-0002";
/// The desk key of Grace, a hydrologist.
pub const GRACE_KEY: &str = "grace-desk-key-0003";
/// The `Authorization` value of Ada.
pub const ADA: &str = "Bearer ada-caller-token-0001";
/// The `Authorization` value of Mallory.
pub const MALLORY: &str = "Bearer mallory-caller-token-0002";
/// The caller list, as `WATERSHED_GAUGE_CALLERS` holds it.
pub const CALLERS: &str = "ada=ada-caller-token-0001,mallory=mallory-caller-token-0002";
/// The hydrologist list, as `WATERSHED_GAUGE_HYDROLOGISTS` holds it.
pub const HYDROLOGISTS: &str = "grace=grace-desk-key-0003";

/// The sign-off form body with the desk key of Grace.
pub fn grace_form() -> String {
    format!("desk_key={GRACE_KEY}")
}

/// A running gauge reader process. Dropping it stops the process.
pub struct GaugeReader {
    child: Child,
    /// `127.0.0.1:<port>`.
    pub addr: String,
    /// The work directory and the log.
    pub dir: tempfile::TempDir,
}

/// One HTTP response.
#[derive(Debug)]
pub struct Reply {
    /// The status code, or 0 when the connection failed.
    pub status: u16,
    /// The body.
    pub body: String,
}

impl Reply {
    /// The body as JSON.
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("JSON body")
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("free port")
}

impl GaugeReader {
    /// Start the binary with its own random signing secret.
    pub fn start() -> Self {
        let bin = PathBuf::from(env!("CARGO_BIN_EXE_watershed-gauge-reader"));
        let dir = tempfile::tempdir().expect("tempdir");
        let port = free_port();
        let log = std::fs::File::create(dir.path().join("gauge-reader.log")).expect("log");
        let mut cmd = Command::new(bin);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("AUTUMN_") {
                cmd.env_remove(key);
            }
        }
        let child = cmd
            .current_dir(dir.path())
            .env("AUTUMN_SERVER__PORT", port.to_string())
            .env("AUTUMN_SERVER__HOST", "127.0.0.1")
            .env(
                "WATERSHED_GAUGE_PUBLIC_URL",
                format!("http://127.0.0.1:{port}"),
            )
            .env("WATERSHED_GAUGE_CALLERS", CALLERS)
            .env("WATERSHED_GAUGE_HYDROLOGISTS", HYDROLOGISTS)
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("log"))
            .stderr(log)
            .spawn()
            .expect("start the gauge reader");
        let reader = Self {
            child,
            addr: format!("127.0.0.1:{port}"),
            dir,
        };
        reader.wait_for("the gauge reader to answer", Duration::from_mins(1), |r| {
            r.request("GET", "/health", &[], None).status == 200
        });
        reader
    }

    /// The process log.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("gauge-reader.log")).unwrap_or_default()
    }

    /// Send one request with extra headers.
    pub fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Reply {
        let Ok(mut stream) = TcpStream::connect(&self.addr) else {
            return Reply {
                status: 0,
                body: String::new(),
            };
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
        let body = body.unwrap_or("");
        let has_type = headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\
             Content-Length: {}\r\n",
            self.addr,
            body.len()
        );
        if !has_type {
            req.push_str("Content-Type: application/json\r\n");
        }
        for (name, value) in headers {
            let _ = write!(req, "{name}: {value}\r\n");
        }
        req.push_str("\r\n");
        req.push_str(body);
        if stream.write_all(req.as_bytes()).is_err() {
            return Reply {
                status: 0,
                body: String::new(),
            };
        }
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let text = String::from_utf8_lossy(&raw).into_owned();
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
        Reply { status, body }
    }

    /// Poll until `ok` holds. Panics with `what` after `deadline`.
    pub fn wait_for(&self, what: &str, deadline: Duration, ok: impl Fn(&Self) -> bool) {
        let end = Instant::now() + deadline;
        while Instant::now() < end {
            if ok(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("timed out waiting for {what}; log:\n{}", self.log());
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

impl Drop for GaugeReader {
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
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Change one character in the middle of a sealed state. A middle
/// character carries six full bits, so the token still decodes and only
/// the seal breaks. The last character can carry pad bits, and a change
/// there can make the token fail to decode instead.
pub fn tamper(token: &str) -> String {
    let mid = token.len() / 2;
    let mut chars: Vec<char> = token.chars().collect();
    chars[mid] = if chars[mid] == 'A' { 'B' } else { 'A' };
    chars.into_iter().collect()
}
