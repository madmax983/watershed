"""Drill core: the check registry, the basin under test, and helpers.

A check is a function `fn(ctx) -> (passed, detail)` registered with
`@check(stage, name)`. A check may return `SKIP` with a reason; a skip is
printed as skipped, never as passed. Checks that need the running basin
use `ctx.basin`; the runner starts it once and stops it at the end.
"""

from __future__ import annotations

import http.client as httpclient
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

ROOT = Path(__file__).resolve().parents[2]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
SKIP = "skip"


@dataclass
class Registered:
    """One registered check."""

    stage: str
    name: str
    fn: Callable[["Context"], tuple]
    needs_basin: bool


REGISTRY: list[Registered] = []


def check(stage: str, name: str, needs_basin: bool = False):
    """Register a check. The full name is `<stage>.<name>`."""

    def wrap(fn):
        REGISTRY.append(Registered(stage, f"{stage}.{name}", fn, needs_basin))
        return fn

    return wrap


@dataclass
class Result:
    """The outcome of one check."""

    name: str
    status: str  # "pass", "fail" or "skip"
    detail: str = ""
    seconds: float = 0.0


def free_port() -> int:
    """A free loopback TCP port."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run(cmd: list[str], cwd: Path | None = None, env: dict | None = None,
        timeout: float = 600, input_text: str | None = None) -> subprocess.CompletedProcess:
    """Run a command and capture its output. Never raises on a non-zero exit."""
    full_env = dict(os.environ)
    if env:
        full_env.update(env)
    try:
        return subprocess.run(cmd, cwd=cwd, env=full_env, capture_output=True, text=True,
                              timeout=timeout, check=False, input=input_text)
    except subprocess.TimeoutExpired as err:
        return subprocess.CompletedProcess(cmd, 124, err.stdout or "", f"timeout after {timeout}s")
    except FileNotFoundError as err:
        return subprocess.CompletedProcess(cmd, 127, "", str(err))


def cargo_home() -> Path:
    """CARGO_HOME, or `~/.cargo` when it is not set."""
    home = os.environ.get("CARGO_HOME")
    return Path(home) if home else Path.home() / ".cargo"


def registry_crate(name: str) -> Path:
    """The source directory of crate `name` (such as `autumn-web-0.12.0`)
    in the cargo registry. The first index under `registry/src` that has it
    wins. When no index has it, the path does not exist; the caller checks."""
    src = cargo_home() / "registry" / "src"
    found = sorted(src.glob(f"*/{name}"))
    return found[0] if found else src / name


def autumn() -> str | None:
    """The `autumn` CLI, or None."""
    return shutil.which("autumn")


def wait_for(what: str, ok: Callable[[], bool], deadline: float = 60.0,
             every: float = 0.25) -> bool:
    """Poll `ok` until it holds or `deadline` seconds pass. Never a fixed sleep."""
    end = time.monotonic() + deadline
    while time.monotonic() < end:
        try:
            if ok():
                return True
        except Exception:  # noqa: BLE001 - a poll may fail while a process starts
            pass
        time.sleep(every)
    return False


def http(method: str, url_host: str, path: str, body: str | bytes | None = None,
         headers: dict | None = None, timeout: float = 10) -> tuple[int, dict, bytes]:
    """One HTTP/1.1 request to `host:port`. Returns status, headers, body."""
    host, port = url_host.rsplit(":", 1)
    conn = httpclient.HTTPConnection(host, int(port), timeout=timeout)
    try:
        payload = body.encode() if isinstance(body, str) else body
        hdrs = {"Connection": "close"}
        if payload is not None:
            hdrs["Content-Type"] = "application/json"
        hdrs.update(headers or {})
        conn.request(method, path, body=payload, headers=hdrs)
        resp = conn.getresponse()
        data = resp.read()
        return resp.status, {k.lower(): v for k, v in resp.getheaders()}, data
    except OSError as err:
        return 0, {}, str(err).encode()
    finally:
        conn.close()


class UnixHTTPConnection(httpclient.HTTPConnection):
    """HTTP over a Unix socket (a station has no TCP listener)."""

    def __init__(self, path: str, timeout: float = 10):
        super().__init__("localhost", timeout=timeout)
        self.unix_path = path

    def connect(self):
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.settimeout(self.timeout)
        sock.connect(self.unix_path)
        self.sock = sock


def unix_http(socket_path: str, method: str, path: str, body: str | None = None,
              headers: dict | None = None) -> tuple[int, dict, bytes]:
    """One HTTP request over a Unix socket."""
    conn = UnixHTTPConnection(socket_path)
    try:
        hdrs = {"Connection": "close", "Host": "localhost"}
        if body is not None:
            hdrs["Content-Type"] = "application/json"
        hdrs.update(headers or {})
        conn.request(method, path, body=body, headers=hdrs)
        resp = conn.getresponse()
        return resp.status, {k.lower(): v for k, v in resp.getheaders()}, resp.read()
    except OSError as err:
        return 0, {}, str(err).encode()
    finally:
        conn.close()


@dataclass
class Basin:
    """A running confluence and its stations."""

    proc: subprocess.Popen
    addr: str
    run_dir: Path
    log: Path

    def get(self, path: str, **kw) -> tuple[int, dict, bytes]:
        return http("GET", self.addr, path, **kw)

    def post(self, path: str, body: str | None = None, **kw) -> tuple[int, dict, bytes]:
        return http("POST", self.addr, path, body, **kw)

    def report(self) -> dict:
        status, _, body = self.get("/api/basin")
        if status != 200:
            raise RuntimeError(f"/api/basin answered {status}")
        return json.loads(body)

    def plan(self) -> dict[str, dict]:
        _, _, body = self.get("/api/plan")
        return {e["name"]: e for e in json.loads(body)}

    def env_file(self, name: str) -> dict[str, str]:
        """The variables the supervisor gave process `name`."""
        out = {}
        for line in (self.run_dir / "env" / f"{name}.env").read_text().splitlines():
            if "=" in line:
                k, v = line.split("=", 1)
                out[k] = v
        return out

    def stop(self) -> None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=20)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()


# R1: the README start command. The drill starts its basin with it, so the
# documented command runs in every drill.
START_COMMAND = "tools/basin.sh"


def start_basin(work: Path) -> Basin:
    """Run START_COMMAND (it builds, then starts every station) and wait for the console."""
    port = free_port()
    run_dir = work / "run"
    log = work / "confluence.log"
    env = {k: v for k, v in os.environ.items() if k != "WATERSHED_STATION_BIN"}
    env.update({
        "CARGO_TARGET_DIR": str(TARGET),
        "WATERSHED_RUN_DIR": str(run_dir),
        "AUTUMN_SERVER__PORT": str(port),
        "AUTUMN_SERVER__HOST": "127.0.0.1",
    })
    with log.open("w") as out:
        proc = subprocess.Popen([str(ROOT / START_COMMAND)], env=env, stdout=out,
                                stderr=subprocess.STDOUT, cwd=work)
    basin = Basin(proc, f"127.0.0.1:{port}", run_dir, log)
    # The deadline covers a build from a clean target.
    up = wait_for("the console", lambda: proc.poll() is not None
                  or basin.get("/api/basin")[0] == 200, 3600)
    if not up or proc.poll() is not None:
        basin.stop()
        raise RuntimeError(f"{START_COMMAND} did not start the console; see {log}")
    return basin


@dataclass
class Context:
    """What a check gets."""

    work: Path
    basin: Basin | None = None
    notes: dict = field(default_factory=dict)

    def need_basin(self) -> Basin:
        if self.basin is None:
            raise RuntimeError("this check needs the basin")
        return self.basin


_SCRATCH: list[Path] = []


def scratch() -> Path:
    """A fresh work directory under target/drill."""
    base = TARGET / "drill"
    base.mkdir(parents=True, exist_ok=True)
    made = Path(tempfile.mkdtemp(prefix="work-", dir=base))
    _SCRATCH.append(made)
    return made


def remove_scratch() -> None:
    """Remove the work directories of this run. Other runs keep theirs."""
    while _SCRATCH:
        shutil.rmtree(_SCRATCH.pop(), ignore_errors=True)


@dataclass
class CargoTestRun:
    """The outcome of one `cargo test -p <package> --test <test>` run."""

    returncode: int
    passed: set[str]
    failed: set[str]
    output: str

    def require(self, names: list[str], entries: str) -> tuple[bool, str]:
        """Pass when every test in `names` passed. `entries` names the
        changelog entries or invariants the tests cover."""
        missing = [n for n in names if n not in self.passed]
        if self.returncode != 0 or missing:
            tail = self.output[-3000:]
            return False, f"{entries}: missing or failed {missing}; exit {self.returncode}\n{tail}"
        return True, f"{entries}: {len(names)} named tests passed ({', '.join(names)})"


def cargo_test(ctx: "Context", package: str, test: str, timeout: float = 3600) -> CargoTestRun:
    """Run one integration test target once per drill and parse each
    `test <name> ... ok|FAILED` line. Later calls reuse the result."""
    key = f"cargo_test:{package}:{test}"
    if key not in ctx.notes:
        out = run(["cargo", "test", "-p", package, "--test", test, "--", "--test-threads=4"],
                  cwd=ROOT, timeout=timeout)
        text = out.stdout + out.stderr
        passed, failed = set(), set()
        for line in text.splitlines():
            parts = line.strip().split(" ... ")
            if len(parts) == 2 and parts[0].startswith("test "):
                name = parts[0][len("test "):].strip()
                (passed if parts[1].strip() == "ok" else failed).add(name)
        ctx.notes[key] = CargoTestRun(out.returncode, passed, failed, text)
    return ctx.notes[key]


def cargo_bin(package: str, binary: str) -> Path:
    """Build the binaries of a package as its tests build them, and return
    the path of one. The test build shares its artefacts with `cargo test`,
    so the drill links no extra copy into the shared target directory."""
    out = run(["cargo", "test", "-q", "-p", package, "--no-run"], cwd=ROOT, timeout=3600)
    if out.returncode != 0:
        raise RuntimeError(f"cargo build {package}/{binary} failed: {out.stderr[-2000:]}")
    return TARGET / "debug" / binary


def clean_env(*args: str | dict) -> dict[str, str]:
    """The process env without some variables.

    A string argument is a prefix to drop; with no prefix, `AUTUMN_` is
    dropped. A dict argument adds variables after the drop.
    """
    prefixes = tuple(a for a in args if isinstance(a, str)) or ("AUTUMN_",)
    env = {k: v for k, v in os.environ.items() if not k.startswith(prefixes)}
    for extra in (a for a in args if isinstance(a, dict)):
        env.update(extra)
    return env


def cargo(args: list[str], timeout: float = 3600, cwd: Path | None = None) -> subprocess.CompletedProcess:
    """Run cargo in the workspace with the shared target dir."""
    return run(["cargo", *args], cwd=cwd or ROOT, env={"CARGO_TARGET_DIR": str(TARGET)},
               timeout=timeout)


def spawn(cmd: list[str], log: Path, env: dict[str, str] | None = None,
          cwd: Path | None = None) -> subprocess.Popen:
    """Start a long-running process with its output in `log`.

    `env` is the whole environment. Build it with `clean_env`.
    """
    with log.open("w") as out:
        return subprocess.Popen(cmd, env=env if env is not None else dict(os.environ),
                                stdout=out, stderr=subprocess.STDOUT, cwd=cwd)


def stop(proc: subprocess.Popen, sig: int | None = None, timeout: float = 20) -> None:
    """Stop a process this drill started: `sig` (default SIGTERM), then kill."""
    if proc.poll() is None:
        if sig is None:
            proc.terminate()
        else:
            proc.send_signal(sig)
        try:
            proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def stop_group(proc: subprocess.Popen, sig: int = signal.SIGINT, timeout: float = 10) -> None:
    """Signal the process group of `proc` (made with start_new_session), then kill it."""
    for each in (sig, signal.SIGKILL):
        try:
            os.killpg(proc.pid, each)
        except ProcessLookupError:
            break
        try:
            proc.wait(timeout=timeout)
            break
        except subprocess.TimeoutExpired:
            continue
    if proc.poll() is None:
        proc.kill()
        proc.wait()


def watch_output(cmd: list[str], log: Path, words: list[str], deadline: float,
                 env: dict[str, str] | None = None) -> tuple[bool, str, subprocess.Popen]:
    """Start `cmd`, poll its output until every word in `words` shows, then stop it.

    Gives (seen, the output without terminal escapes, the stopped process).
    """
    with log.open("w") as out:
        proc = subprocess.Popen(cmd, env=env, stdout=out, stderr=subprocess.STDOUT,
                                stdin=subprocess.DEVNULL, start_new_session=True)

    def text() -> str:
        return re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", " ", log.read_text(errors="replace"))

    try:
        seen = wait_for("the output", lambda: all(w in text() for w in words)
                        or proc.poll() is not None, deadline)
        seen = seen and all(w in text() for w in words)
    finally:
        stop_group(proc)
    return seen, text(), proc


def access_log(log: Path) -> list[tuple[str, str, int, str]]:
    """The `METHOD path status lane` lines of an `autumn edge serve` log."""
    lines = []
    for line in log.read_text(errors="replace").splitlines():
        parts = line.split(" ")
        if len(parts) >= 5 and parts[2].isdigit() and parts[-1].endswith("ms"):
            lines.append((parts[0], parts[1], int(parts[2]), " ".join(parts[3:-1])))
    return lines


def port_is_free(port: int) -> bool:
    """True when nothing listens on loopback `port`."""
    with socket.socket() as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", port))
        except OSError:
            return False
    return True
