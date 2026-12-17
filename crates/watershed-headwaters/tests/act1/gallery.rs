//! Entry 44: the story gallery lists every catalogue fixture as `ui-<id>`.
//!
//! `TestApp` has no story gallery, so these tests boot the real binary.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The app binary, killed on drop.
struct App {
    child: Child,
    addr: String,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("port")
}

fn get(addr: &str, path: &str) -> (u16, String) {
    let Ok(mut stream) = TcpStream::connect(addr) else {
        return (0, String::new());
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(req.as_bytes());
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, text)
}

fn start(stories: bool) -> App {
    let addr = format!("127.0.0.1:{}", free_port());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_watershed-headwaters"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("AUTUMN_") {
            cmd.env_remove(key);
        }
    }
    let port = addr
        .rsplit_once(':')
        .map(|(_, p)| p.to_owned())
        .expect("port");
    let child = cmd
        .env("AUTUMN_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
        .env("AUTUMN_SERVER__HOST", "127.0.0.1")
        .env("AUTUMN_SERVER__PORT", port)
        .env("AUTUMN_STORIES__ENABLED", stories.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the app");
    let app = App { child, addr };
    let end = Instant::now() + Duration::from_mins(1);
    while get(&app.addr, "/").0 != 200 {
        assert!(Instant::now() < end, "the app did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    app
}

#[test]
fn the_gallery_lists_every_fixture() {
    let app = start(true);
    let (status, index) = get(&app.addr, "/_stories");
    assert_eq!(status, 200);
    for fixture in watershed_ui::catalogue().fixtures() {
        let slug = format!("ui-{}", fixture.id);
        assert!(
            index.contains(&format!("/_stories/{slug}")),
            "{slug} is not listed"
        );
        let (status, page) = get(&app.addr, &format!("/_stories/{slug}/page"));
        assert_eq!(status, 200, "{slug}");
        assert!(
            page.contains(watershed_ui::WATERSHED_CSS_PATH),
            "{slug}: no shell CSS"
        );
    }
}

/// Boundary: a slug with no fixture is 404.
#[test]
fn an_unknown_story_is_404() {
    let app = start(true);
    assert_eq!(get(&app.addr, "/_stories/ui-no-such/page").0, 404);
}

/// Boundary: the gallery is off unless `[stories] enabled = true`.
#[test]
fn the_gallery_is_off_when_stories_are_off() {
    let app = start(false);
    assert_eq!(get(&app.addr, "/_stories").0, 404);
    assert_eq!(get(&app.addr, "/s/cedar").0, 200);
}
