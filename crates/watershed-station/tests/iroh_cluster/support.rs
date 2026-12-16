//! Helpers for the iroh and cluster tests: temp dirs, keys, real station
//! processes reached over their Unix sockets, and polling.

use std::io::{Read as _, Write as _};
use std::net::UdpSocket;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// A cluster secret for the tests: 32 bytes.
pub const SECRET: &str = "watershed-iroh-test-secret-32by!";

/// A fresh directory under the system temp dir, removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    /// Make a new empty directory.
    #[must_use]
    pub fn new(tag: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ws-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    /// The path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A free loopback UDP port.
#[must_use]
pub fn free_udp_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .expect("udp port")
}

/// Make the key file at `path` and return its endpoint id.
#[must_use]
pub fn key_id(path: &Path) -> String {
    autumn_web::iroh::load_or_create_secret_key(path)
        .expect("key")
        .public()
        .to_string()
}

/// One iroh member: its key, id and UDP address.
#[derive(Debug, Clone)]
pub struct Member {
    /// The name, for the cluster node id and the files.
    pub name: String,
    /// The key file.
    pub key: PathBuf,
    /// The endpoint id.
    pub id: String,
    /// The UDP port it binds.
    pub udp: u16,
}

impl Member {
    /// A member with a new key in `dir`.
    #[must_use]
    pub fn new(dir: &Path, name: &str) -> Self {
        let key = dir.join(format!("{name}.key"));
        let id = key_id(&key);
        Self {
            name: name.to_owned(),
            key,
            id,
            udp: free_udp_port(),
        }
    }

    /// `<id>@127.0.0.1:<port>`.
    #[must_use]
    pub fn dial(&self) -> String {
        format!("{}@127.0.0.1:{}", self.id, self.udp)
    }

    /// The iroh and cluster variables of this member.
    #[must_use]
    pub fn vars(&self, seeds: &[&Self]) -> Vec<(String, String)> {
        let seeds: Vec<String> = seeds.iter().map(|m| m.dial()).collect();
        // An empty `SEED_PEERS` is one blank seed, and boot refuses it
        // (finding: see `config::an_empty_env_seed_list_is_one_blank_seed`).
        let seeds = (!seeds.is_empty()).then(|| ("AUTUMN_CLUSTER__SEED_PEERS", seeds.join(",")));
        [
            ("AUTUMN_IROH__ENABLED", "true".to_owned()),
            (
                "AUTUMN_IROH__SECRET_KEY_PATH",
                self.key.display().to_string(),
            ),
            ("AUTUMN_IROH__BIND_ADDR", format!("127.0.0.1:{}", self.udp)),
            ("AUTUMN_IROH__RELAY", "disabled".to_owned()),
            ("AUTUMN_IROH__ADDRESS_LOOKUP", "static".to_owned()),
            ("AUTUMN_CLUSTER__ENABLED", "true".to_owned()),
            ("AUTUMN_CLUSTER__SECRET", SECRET.to_owned()),
            ("AUTUMN_CLUSTER__TRANSPORT", "iroh".to_owned()),
            ("AUTUMN_CLUSTER__NODE_ID", self.name.clone()),
            ("AUTUMN_CLUSTER__PUSH_INTERVAL_MS", "100".to_owned()),
            ("AUTUMN_CLUSTER__SUSPICION_TIMEOUT_MS", "1500".to_owned()),
            ("WATERSHED_SLUG", "cedar".to_owned()),
        ]
        .into_iter()
        .chain(seeds)
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
    }
}

/// A real station process, killed on drop.
pub struct Station {
    child: Child,
    /// The Unix socket that replaces its TCP listener.
    pub socket: PathBuf,
    /// Its log file.
    pub log: PathBuf,
}

impl Station {
    /// Start the station binary in `dir` as `name` with `vars`.
    #[must_use]
    pub fn start(dir: &Path, name: &str, vars: &[(String, String)]) -> Self {
        let socket = dir.join(format!("{name}.sock"));
        let log = dir.join(format!("{name}.log"));
        let out = std::fs::File::create(&log).expect("log");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_watershed-station"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("AUTUMN_") || key.starts_with("WATERSHED_") {
                cmd.env_remove(key.as_ref());
            }
        }
        let child = cmd
            .envs(vars.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .env("AUTUMN_SERVER__UNIX_SOCKET", &socket)
            .env("AUTUMN_LOG__FORMAT", "Json")
            .current_dir(dir)
            .stdout(out.try_clone().expect("log"))
            .stderr(out)
            .spawn()
            .expect("start a station");
        Self { child, socket, log }
    }

    /// Send one request over the Unix socket. Returns status and body.
    #[must_use]
    pub fn request(&self, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        let Ok(mut stream) = UnixStream::connect(&self.socket) else {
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
        split_answer(&raw)
    }

    /// `GET path`.
    #[must_use]
    pub fn get(&self, path: &str) -> (u16, String) {
        self.request("GET", path, None)
    }

    /// The members this station sees, as `<node id> <status>` lines.
    #[must_use]
    pub fn members(&self) -> Vec<String> {
        let (status, body) = self.get("/basin");
        if status != 200 {
            return Vec::new();
        }
        serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| {
                v["members"].as_array().map(|a| {
                    a.iter()
                        .filter_map(|m| m.as_str().map(str::to_owned))
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    /// Whether the members include node `name`.
    #[must_use]
    pub fn sees(&self, name: &str) -> bool {
        self.members()
            .iter()
            .any(|m| m.split_whitespace().next() == Some(name))
    }

    /// The basin total this station sees.
    #[must_use]
    pub fn total(&self) -> u64 {
        let (_, body) = self.get("/basin");
        serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["total"].as_u64())
            .unwrap_or(0)
    }

    /// The log so far.
    #[must_use]
    pub fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// Wait until the station answers on its socket.
    pub fn wait_up(&self) {
        eventually("the station to answer", Duration::from_mins(1), || {
            self.get("/actuator/health").0 == 200
        });
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Split a raw HTTP/1.1 answer into status and body. Chunked bodies are
/// joined.
#[must_use]
pub fn split_answer(raw: &[u8]) -> (u16, String) {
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

/// Poll `ok` until it holds or `deadline` passes. Never a fixed sleep.
pub fn eventually(what: &str, deadline: Duration, ok: impl Fn() -> bool) {
    assert!(within(deadline, ok), "timed out waiting for {what}");
}

/// Poll `ok` until it holds or `deadline` passes. True if it held.
#[must_use]
pub fn within(deadline: Duration, ok: impl Fn() -> bool) -> bool {
    let end = Instant::now() + deadline;
    while Instant::now() < end {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}
