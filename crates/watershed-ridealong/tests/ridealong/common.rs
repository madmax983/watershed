//! Real-process helpers: start the gauge house binary, make a CA and a
//! server certificate with `openssl`, speak HTTP/1.1, TLS and HTTP/3, and
//! poll with a deadline.

#![allow(
    dead_code,
    clippy::expect_used,
    clippy::missing_panics_doc,
    reason = "test helpers"
)]

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Buf as _;
use rustls::crypto::CryptoProvider;
use rustls_pki_types::{CertificateDer, ServerName, pem::PemObject as _};

/// The longest wait for a process or a request.
pub const DEADLINE: Duration = Duration::from_mins(1);

/// The mark in an `autumn.toml` that stands for the work directory.
pub const DIR_MARK: &str = "@WORKDIR@";

/// A free loopback TCP port. HTTP/3 binds the same number on UDP.
pub fn free_port() -> u16 {
    loop {
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .expect("free port");
        if std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// Poll `ok` until it holds or `deadline` passes.
pub fn poll(deadline: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + deadline;
    while Instant::now() < end {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// A running gauge house. Dropping it stops the process.
pub struct House {
    child: Child,
    /// The TCP (and UDP) port.
    pub port: u16,
    /// The work directory: `autumn.toml`, certificates and the log.
    pub dir: tempfile::TempDir,
}

/// What a start gives back.
pub enum Started {
    /// The process listens on its port.
    Running(House),
    /// The process exited first, with this status and log.
    Exited(ExitStatus, String),
}

impl House {
    /// Write `autumn.toml` (with [`DIR_MARK`] replaced by the work directory),
    /// then start the binary with `vars`. `prepare` can add files first.
    pub fn launch(toml: &str, vars: &[(&str, &str)], prepare: impl FnOnce(&Path)) -> Started {
        Self::launch_within(DEADLINE, toml, vars, prepare)
    }

    /// [`House::launch`] with a start deadline.
    pub fn launch_within(
        deadline: Duration,
        toml: &str,
        vars: &[(&str, &str)],
        prepare: impl FnOnce(&Path),
    ) -> Started {
        let dir = tempfile::tempdir().expect("tempdir");
        prepare(dir.path());
        let toml = toml.replace(DIR_MARK, &dir.path().display().to_string());
        std::fs::write(dir.path().join("autumn.toml"), toml).expect("autumn.toml");
        let port = free_port();
        let log = std::fs::File::create(dir.path().join("house.log")).expect("log");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_gauge-house"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("AUTUMN_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(dir.path())
            .env("AUTUMN_SERVER__PORT", port.to_string())
            .env("AUTUMN_SERVER__HOST", "127.0.0.1");
        for (k, v) in vars {
            cmd.env(k, v);
        }
        let child = cmd
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("log"))
            .stderr(log)
            .spawn()
            .expect("start the gauge house");
        // Own the child before the first assert: a failed start drops the
        // house, and the drop stops the process.
        let mut house = Self { child, port, dir };
        let mut exited = None;
        let up = poll(deadline, || {
            if let Ok(Some(status)) = house.child.try_wait() {
                exited = Some(status);
                return true;
            }
            TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
        assert!(up, "the gauge house did not start");
        match exited {
            Some(status) => Started::Exited(status, house.log()),
            None => Started::Running(house),
        }
    }

    /// Start and expect the process to run.
    pub fn start(toml: &str, vars: &[(&str, &str)], prepare: impl FnOnce(&Path)) -> Self {
        match Self::launch(toml, vars, prepare) {
            Started::Running(house) => house,
            Started::Exited(status, log) => panic!("the gauge house exited: {status}\n{log}"),
        }
    }

    /// The process log.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("house.log")).unwrap_or_default()
    }

    /// A file in the work directory.
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// One plain HTTP/1.1 request.
    pub fn http(&self, method: &str, path: &str, headers: &[(&str, &str)]) -> Reply {
        let host = format!("localhost:{}", self.port);
        http_request(self.port, method, path, &host, headers)
    }
}

impl Drop for House {
    fn drop(&mut self) {
        // A reaped child's id may belong to another process now.
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .stdout(Stdio::null())
            .status();
        let stopped = poll(Duration::from_secs(15), || {
            matches!(self.child.try_wait(), Ok(Some(_)))
        });
        if !stopped {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// One HTTP response.
#[derive(Debug, Default)]
pub struct Reply {
    /// The status, or 0 when the connection failed.
    pub status: u16,
    /// The headers, with lowercase names.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: String,
}

impl Reply {
    /// The first value of header `name`.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The body as JSON.
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("JSON body")
    }
}

/// One HTTP/1.1 request with a chosen `Host` header.
pub fn http_request(
    port: u16,
    method: &str,
    path: &str,
    host: &str,
    headers: &[(&str, &str)],
) -> Reply {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return Reply::default();
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in headers {
        let _ = write!(req, "{name}: {value}\r\n");
    }
    req.push_str("Content-Length: 0\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return Reply::default();
    }
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    parse_reply(&String::from_utf8_lossy(&raw))
}

fn parse_reply(text: &str) -> Reply {
    let Some((head, rest)) = text.split_once("\r\n\r\n") else {
        return Reply::default();
    };
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let chunked = headers
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.contains("chunked"));
    let body = if chunked {
        dechunk(rest)
    } else {
        rest.to_owned()
    };
    Reply {
        status,
        headers,
        body,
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

// ── certificates ────────────────────────────────────────────────────────

/// Make `ca.pem`, `server.pem` and `server.key` in `dir` with `openssl`.
/// The server certificate names `localhost` and `127.0.0.1`.
pub fn make_certs(dir: &Path) {
    let run = |args: &[&str]| {
        let out = Command::new("openssl")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("openssl runs");
        assert!(
            out.status.success(),
            "openssl {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let ec = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1"];
    let mut ca = vec!["req", "-x509", "-nodes", "-days", "2"];
    ca.extend(ec);
    ca.extend([
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
        "-subj",
        "/CN=Watershed test CA",
    ]);
    ca.extend(["-addext", "basicConstraints=critical,CA:TRUE"]);
    ca.extend(["-addext", "keyUsage=critical,keyCertSign,cRLSign"]);
    run(&ca);
    let mut csr = vec!["req", "-nodes"];
    csr.extend(ec);
    csr.extend([
        "-keyout",
        "server.key",
        "-out",
        "server.csr",
        "-subj",
        "/CN=localhost",
    ]);
    run(&csr);
    std::fs::write(
        dir.join("server.ext"),
        "subjectAltName=DNS:localhost,IP:127.0.0.1\n\
         basicConstraints=critical,CA:FALSE\n\
         keyUsage=critical,digitalSignature\n\
         extendedKeyUsage=serverAuth\n",
    )
    .expect("ext file");
    run(&[
        "x509",
        "-req",
        "-in",
        "server.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-days",
        "2",
        "-extfile",
        "server.ext",
        "-out",
        "server.pem",
    ]);
}

/// The `[server.tls]` table for the certificates of [`make_certs`].
pub fn tls_table(extra: &str) -> String {
    format!(
        "[server.tls]\ncert_path = \"{DIR_MARK}/server.pem\"\nkey_path = \"{DIR_MARK}/server.key\"\n{extra}\n"
    )
}

// ── TLS clients ─────────────────────────────────────────────────────────

/// A crypto provider with only the classical groups X25519 and P-256.
pub fn classical_provider() -> Arc<CryptoProvider> {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    Arc::new(CryptoProvider {
        kx_groups: vec![kx_group::X25519, kx_group::SECP256R1],
        ..default_provider()
    })
}

/// A crypto provider with only the hybrid post-quantum group.
pub fn post_quantum_provider() -> Arc<CryptoProvider> {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    Arc::new(CryptoProvider {
        kx_groups: vec![kx_group::X25519MLKEM768],
        ..default_provider()
    })
}

/// A TLS 1.3 client config that trusts `ca.pem` in `dir`.
pub fn client_config(
    dir: &Path,
    provider: Arc<CryptoProvider>,
    alpn: &[&[u8]],
) -> rustls::ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    let ca = CertificateDer::from_pem_file(dir.join("ca.pem")).expect("ca.pem");
    roots.add(ca).expect("trust the CA");
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    config
}

/// A TLS handshake over TCP, then `GET path` over HTTP/1.1. Returns the
/// negotiated group and the reply, or the handshake error.
pub fn tls_get(
    port: u16,
    config: rustls::ClientConfig,
    path: &str,
) -> Result<(rustls::NamedGroup, Reply), String> {
    let name = ServerName::try_from("localhost").map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    let sock = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(conn, sock);
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    tls.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    match tls.read_to_end(&mut raw) {
        Ok(_) => {}
        // A server may close with no close_notify after the response.
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && !raw.is_empty() => {}
        Err(e) => return Err(e.to_string()),
    }
    let group = tls
        .conn
        .negotiated_key_exchange_group()
        .map(rustls::crypto::SupportedKxGroup::name)
        .ok_or("no key exchange group")?;
    Ok((group, parse_reply(&String::from_utf8_lossy(&raw))))
}

/// `curl` with the test CA. Returns exit code, headers and body.
pub fn curl(dir: &Path, port: u16, version: &str, path: &str) -> (i32, String) {
    let out = Command::new("curl")
        .args(["-sS", "-D", "-", version, "--max-time", "20", "--cacert"])
        .arg(dir.join("ca.pem"))
        .args([
            "--resolve",
            &format!("localhost:{port}:127.0.0.1"),
            &format!("https://localhost:{port}{path}"),
        ])
        .output()
        .expect("curl runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code().unwrap_or(-1), text)
}

// ── HTTP/3 client ───────────────────────────────────────────────────────

/// One HTTP/3 response.
#[derive(Debug)]
pub struct H3Reply {
    /// The status.
    pub status: u16,
    /// The headers.
    pub headers: http::HeaderMap,
    /// The body.
    pub body: String,
}

/// Connect over QUIC with `provider`, send `GET path` over HTTP/3.
pub async fn h3_get(
    dir: &Path,
    port: u16,
    provider: Arc<CryptoProvider>,
    path: &str,
) -> Result<H3Reply, String> {
    let tls = client_config(dir, provider, &[b"h3"]);
    let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| e.to_string())?;
    let any: SocketAddr = "127.0.0.1:0"
        .parse()
        .map_err(|e: std::net::AddrParseError| e.to_string())?;
    let mut endpoint = quinn::Endpoint::client(any).map_err(|e| e.to_string())?;
    endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(quic)));
    let server: SocketAddr = ([127, 0, 0, 1], port).into();
    let fut = async {
        let conn = endpoint
            .connect(server, "localhost")
            .map_err(|e| e.to_string())?
            .await
            .map_err(|e| e.to_string())?;
        let (mut driver, mut send) = h3::client::new(h3_quinn::Connection::new(conn))
            .await
            .map_err(|e| e.to_string())?;
        let drive = tokio::spawn(async move {
            let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
        });
        let req = http::Request::get(format!("https://localhost:{port}{path}"))
            .body(())
            .map_err(|e| e.to_string())?;
        let mut stream = send.send_request(req).await.map_err(|e| e.to_string())?;
        stream.finish().await.map_err(|e| e.to_string())?;
        let resp = stream.recv_response().await.map_err(|e| e.to_string())?;
        let mut body = Vec::new();
        while let Some(mut chunk) = stream.recv_data().await.map_err(|e| e.to_string())? {
            let n = chunk.remaining();
            body.extend_from_slice(&chunk.copy_to_bytes(n));
        }
        drive.abort();
        Ok(H3Reply {
            status: resp.status().as_u16(),
            headers: resp.headers().clone(),
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    };
    let out = tokio::time::timeout(Duration::from_secs(20), fut)
        .await
        .map_err(|_| "HTTP/3 request timed out".to_owned())?;
    endpoint.close(0u32.into(), b"done");
    out
}
