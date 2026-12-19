//! Bind to local IPv4 loopback. Each client that sends data gets one SSH
//! process with that client's socket as stdin and stdout.

use smop::{Context as _, Result, anyhow::ensure};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

/// Serve the local console tunnel until the user stops it.
pub fn console(app: &str, port: u16) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .with_context(|| format!("listen on 127.0.0.1:{port}"))?;
    println!("Open http://{}/console", listener.local_addr()?);

    for client in listener.incoming() {
        let stream = client.context("accept a local connection")?;
        let app = app.to_owned();
        thread::Builder::new().spawn(move || {
            if let Err(error) = forward(stream, &app) {
                eprintln!("fly-console: {error:#}");
            }
        })?;
    }
    Ok(())
}

fn forward(stream: TcpStream, app: &str) -> Result<()> {
    // Browsers can open a connection before they have a request to send.
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    match stream.peek(&mut [0]) {
        Ok(0) => return Ok(()),
        Ok(_) => stream.set_read_timeout(None)?,
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    }

    let input = OwnedFd::from(stream.try_clone()?);
    let output = OwnedFd::from(stream);
    let status = Command::new("fly")
        .args([
            "ssh",
            "console",
            "--app",
            app,
            "--quiet",
            "--command",
            "socat -T 60 STDIO TCP4:127.0.0.1:3000",
        ])
        .stdin(Stdio::from(input))
        .stdout(Stdio::from(output))
        .status()
        .context("run fly ssh console")?;
    ensure!(status.success(), "fly ssh console returned {status}");
    Ok(())
}
