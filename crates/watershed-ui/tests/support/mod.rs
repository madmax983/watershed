//! Helpers for the preview tests: the static dir, raw HTTP and polling.

#![allow(dead_code, clippy::expect_used, clippy::panic, reason = "test helpers")]

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The UI crate's own `static/` directory.
#[must_use]
pub fn static_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/static"))
}

/// A free loopback TCP port.
#[must_use]
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("free port")
}

/// One HTTP/1.1 answer: status, raw head and body.
#[derive(Debug)]
pub struct Answer {
    /// The status code. 0 when the connection failed.
    pub status: u16,
    /// The header lines, lower case.
    pub head: String,
    /// The body bytes.
    pub body: Vec<u8>,
}

impl Answer {
    /// The body as text.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The value of one header, by lower-case name.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|line| {
            line.split_once(':')
                .filter(|(k, _)| k.trim() == name)
                .map(|(_, v)| v.trim().to_owned())
        })
    }
}

/// Send one request to `addr` and read the whole answer.
#[must_use]
pub fn request(addr: &str, method: &str, path: &str, body: &str) -> Answer {
    let Ok(mut stream) = TcpStream::connect(addr) else {
        return Answer {
            status: 0,
            head: String::new(),
            body: Vec::new(),
        };
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(req.as_bytes());
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let body = raw.get(split + 4..).unwrap_or_default().to_vec();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Answer { status, head, body }
}

/// `GET path` from `addr`.
#[must_use]
pub fn get(addr: &str, path: &str) -> Answer {
    request(addr, "GET", path, "")
}

/// Poll `ok` until it holds or `deadline` passes. Never a fixed sleep.
pub fn eventually(what: &str, deadline: Duration, ok: impl Fn() -> bool) {
    let end = Instant::now() + deadline;
    while Instant::now() < end {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}
