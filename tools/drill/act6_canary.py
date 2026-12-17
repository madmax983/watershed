"""Act 6, the canary: a faulty release (R4, R9; entries 1, 2, 3, 9, 31, 39, 41, 42).

The stage builds a stable and a canary station, runs both as real
processes on Unix sockets, and sends the same request mix to each. Then it
runs each Autumn command on the real logs and checks its exit code.
"""

from __future__ import annotations

import json
import os
import random
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from datetime import datetime, timedelta, timezone
from pathlib import Path

from .core import (
    ROOT, SKIP, TARGET, autumn, check, clean_env, free_port, registry_crate, run, scratch,
    stop, unix_http, wait_for,
)

STAGE = "act6"
PKG = "watershed-station"
EXAMPLE = "release_station"
GATE_DIR = ROOT / "crates" / "watershed-station" / "release-gate"
EXPERIMENT = "gauge-form-layout"
VARIANT_HEADER = "x-watershed-variant"
FORM = "application/x-www-form-urlencoded"
GRID_MINUTES = 20
PG_BIN = Path("/usr/lib/postgresql/16/bin")
MIGRATION = (registry_crate("autumn-web-0.12.0") / "migrations"
             / "20260530300000_create_experiments" / "up.sql")
TRIAGE_FAMILY = "gauge form: the layout template is missing"

# The request mix, after the changelog recipes: a busy read route, a quiet
# POST route (40 posts), a route with a wide latency spread, and a route
# with fewer than 30 requests.
LEVEL_READS = 2000
FORM_VIEWS = 1000
READINGS = 40
TRENDS = 1000
RARE = 5
BAD_WINDOWS = 5


@dataclass
class Station:
    """One running release station."""

    name: str
    proc: subprocess.Popen
    socket: str
    cwd: Path
    log: Path
    sent: int = 0

    def call(self, method: str, path: str, body: str | None = None,
             headers: dict | None = None) -> tuple[int, dict, bytes]:
        answer = unix_http(self.socket, method, path, body, headers)
        if answer[0]:
            self.sent += 1
        return answer


@dataclass
class Release:
    """The logs and results of one act 6 run."""

    work: Path
    files: dict[str, Path] = field(default_factory=dict)
    assignments: dict[str, dict[str, str]] = field(default_factory=dict)
    counts: dict[str, dict] = field(default_factory=dict)
    rollback: dict = field(default_factory=dict)
    shared_dir: dict = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)


def _build(features: list[str]) -> subprocess.CompletedProcess:
    return run(["cargo", "build", "-q", "-p", PKG, "--example", EXAMPLE, *features],
               cwd=ROOT, timeout=3600)


def _binary(dest: Path, features: list[str]) -> Path:
    """Build the release station example and copy it to `dest`."""
    out = _build(features)
    if out.returncode != 0:
        raise RuntimeError(f"cargo build {features}: {out.stderr[-2000:]}")
    shutil.copy2(TARGET / "debug" / "examples" / EXAMPLE, dest)
    return dest


def _start(name: str, binary: Path, work: Path, extra: dict | None = None) -> Station:
    cwd = work / name
    cwd.mkdir(parents=True, exist_ok=True)
    sock = str(cwd / "station.sock")
    env = clean_env({
        "WATERSHED_ROLE": "station",
        "WATERSHED_SLUG": "upper-ford",
        "WATERSHED_PARENT_PID": str(os.getpid()),
        "AUTUMN_LOG__FORMAT": "Json",
        "AUTUMN_SERVER__UNIX_SOCKET": sock,
        **(extra or {}),
    })
    log = cwd / "station.log"
    with log.open("w") as out:
        proc = subprocess.Popen([str(binary)], env=env, cwd=cwd, stdout=out,
                                stderr=subprocess.STDOUT)
    station = Station(name, proc, sock, cwd, log)
    if not wait_for(name, lambda: station.call("GET", "/release")[0] == 200, 60):
        stop(proc)
        raise RuntimeError(f"{name} did not listen; see {log}")
    return station


def _mix(seed: int) -> list[tuple[str, str, str | None]]:
    """The request mix: `(method, path, form)`, in a seeded order."""
    reqs: list[tuple[str, str, str | None]] = []
    reqs += [("GET", "/level", None)] * LEVEL_READS
    reqs += [("GET", f"/gauge?observer=obs-{seed}-{i}", None) for i in range(FORM_VIEWS)]
    reqs += [("POST", "/gauge/readings", f"observer=obs-{seed}-{i}&stage_cm={100 + i}")
             for i in range(READINGS)]
    reqs += [("GET", f"/trend/{w}", None) for w in range(1, TRENDS + 1)]
    reqs += [("GET", "/release", None)] * RARE
    rng = random.Random(seed)
    reqs += [("GET", f"/trend/{rng.randint(1001, 99999)}", None) for _ in range(BAD_WINDOWS)]
    rng.shuffle(reqs)
    return reqs


def _drive(stations: list[Station], mix, release: Release) -> None:
    """Send each request of `mix` to every station at the same time."""

    def one(station: Station, req):
        method, path, form = req
        headers = {"Content-Type": FORM} if form else None
        status, hdrs, _ = station.call(method, path, form, headers)
        return station.name, method, path, status, hdrs.get(VARIANT_HEADER)

    with ThreadPoolExecutor(max_workers=32 * len(stations)) as pool:
        futures = [pool.submit(one, s, r) for r in mix for s in stations]
        for fut in futures:
            name, method, path, status, variant = fut.result()
            route = "/trend/{window}" if path.startswith("/trend/") else path.split("?")[0]
            tally = release.counts.setdefault(name, {})
            key = f"{method} {route} {status}"
            tally[key] = tally.get(key, 0) + 1
            if variant:
                observer = path.split("observer=", 1)[1]
                release.assignments.setdefault(name, {})[observer] = variant


def _lines(log: Path) -> list[dict]:
    out = []
    for line in log.read_text(errors="replace").splitlines():
        if line.startswith("{"):
            try:
                out.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    return out


def _served(log: Path) -> int:
    return sum(1 for e in _lines(log) if e.get("fields", {}).get("message") == "request served")


def _collect(station: Station, work: Path) -> tuple[Path, Path]:
    """Split a station's log into its access lines and its WARN/ERROR events."""
    if not wait_for(f"{station.name} log", lambda: _served(station.log) >= station.sent, 30):
        raise RuntimeError(f"{station.name}: {_served(station.log)} access lines for "
                           f"{station.sent} requests")
    access = work / f"{station.name}.access.jsonl"
    events = work / f"{station.name}.events.jsonl"
    with access.open("w") as a, events.open("w") as e:
        for line in station.log.read_text(errors="replace").splitlines():
            if not line.startswith("{"):
                continue
            entry = json.loads(line)
            if entry.get("fields", {}).get("message") == "request served":
                a.write(line + "\n")
            elif entry.get("level") in ("WARN", "ERROR"):
                e.write(line + "\n")
    return access, events


def _release(ctx) -> Release:
    """Build, run, drive and collect once per drill. A failure is kept, so
    each later check reports it and does not build again."""
    if "act6" not in ctx.notes:
        try:
            ctx.notes["act6"] = _release_run()
        except Exception as err:  # noqa: BLE001 - kept for each check
            ctx.notes["act6"] = err
    if isinstance(ctx.notes["act6"], Exception):
        raise ctx.notes["act6"]
    return ctx.notes["act6"]


def _release_run() -> Release:
    work = scratch()
    rel = Release(work)
    bins = work / "bin"
    bins.mkdir()
    started: list[Station] = []
    try:
        stable_bin = _binary(bins / "stable-station", [])
        canary_bin = _binary(bins / "canary-station", ["--features", "canary"])
        rel.notes.append("built: cargo build -p watershed-station --example release_station "
                         "[--features canary]; the example keeps target/debug/watershed-station")
        started.append(_start("stable", stable_bin, work))
        started.append(_start("canary", canary_bin, work, {"AUTUMN_CANARY": "true"}))
        stable, canary = started
        names = {s.name: s.call("GET", "/release")[2].decode() for s in (stable, canary)}
        if names != {"stable": "stable", "canary": "canary"}:
            raise RuntimeError(f"the binaries are not the two releases: {names}")
        _drive([stable, canary], _mix(1), rel)
        for s in (stable, canary):
            rel.files[f"{s.name}.access"], rel.files[f"{s.name}.events"] = _collect(s, work)
        rel.rollback = _rollback(rel, stable, canary)
        while started:
            stop(started.pop().proc)
        # A second stable run with another seed: the same message families
        # with other digits, for the triage control.
        started.append(_start("stable-2", stable_bin, work))
        mix = _mix(2)
        bad = [r for r in mix if r[1].startswith("/trend/") and int(r[1][7:]) > 1000]
        _drive(started, bad + [r for r in mix if r[1].startswith("/gauge?")][:200], rel)
        _, rel.files["stable-2.events"] = _collect(started[0], work)
        stop(started.pop().proc)
        rel.shared_dir = _shared_dir(rel, stable_bin)
    finally:
        while started:
            stop(started.pop().proc)
        # The logs stay for a reader; the two binary copies (about 180 MB
        # each) do not, also when the run fails.
        shutil.rmtree(bins, ignore_errors=True)
    return rel


def _shared_dir(rel: Release, binary: Path) -> dict:
    """A stable replica (no AUTUMN_CANARY) in the directory where the
    verdict writes the rollback flag."""
    replica = _start("shared-dir", binary, rel.work)
    try:
        before = replica.call("GET", "/release")[2].decode()
        out = _verdict(rel, rel.files["stable.access"], rel.files["canary.access"],
                       "--errors", "--rollback", cwd=replica.cwd)
        drained = wait_for("the stable replica drains", lambda: replica.proc.poll() is not None,
                           30)
        return {"release": before, "exit": out.returncode, "drained": drained,
                "code": replica.proc.poll()}
    finally:
        stop(replica.proc)


def _verdict(rel: Release, baseline: Path, candidate: Path, *flags: str,
             cwd: Path | None = None) -> subprocess.CompletedProcess:
    return run([autumn(), "canary", "verdict", "--baseline", str(baseline),
                "--candidate", str(candidate), *flags], cwd=cwd or rel.work)


def _rollback(rel: Release, stable: Station, canary: Station) -> dict:
    """Entry 41 while both replicas run: the verdict writes the flag file in
    the canary's directory, and the canary replica drains and exits."""
    out = _verdict(rel, rel.files["stable.access"], rel.files["canary.access"],
                   "--by-route", "--errors", "--rollback", cwd=canary.cwd)
    flag = canary.cwd / "tmp" / "autumn-canary-rollback.json"
    exited = wait_for("the canary drains", lambda: canary.proc.poll() is not None, 30)
    return {
        "exit": out.returncode,
        # The verdict writes its report to stderr.
        "report": out.stdout + out.stderr,
        "flag": flag.read_text() if flag.exists() else None,
        "canary_exited": exited,
        "canary_code": canary.proc.poll(),
        "stable_serves": stable.call("GET", "/release")[0] == 200,
    }


def _need_cli():
    return None if autumn() else (SKIP, "the autumn CLI is not on PATH")


def _filter(rel: Release, src: str, name: str, keep) -> Path:
    out = rel.work / name
    with out.open("w") as f:
        for line in rel.files[src].read_text().splitlines():
            if keep(json.loads(line)["fields"]):
                f.write(line + "\n")
    return out


def _route(fields: dict) -> str:
    return f"{fields['method']} {fields['route']}"


def _on_grid(rel: Release, src: str, minutes: int = GRID_MINUTES) -> Path:
    """The real access lines of `src`, in their real order, with timestamps
    spread evenly over `minutes`. Nothing else in a line changes."""
    entries = [json.loads(l) for l in rel.files[src].read_text().splitlines()]
    entries.sort(key=lambda e: e["timestamp"])
    first = datetime.strptime(entries[0]["timestamp"][:19], "%Y-%m-%dT%H:%M:%S")
    start = first.replace(second=0, tzinfo=timezone.utc)
    step = timedelta(minutes=minutes) / len(entries)
    out = rel.work / f"{src}.grid.jsonl"
    with out.open("w") as f:
        for i, entry in enumerate(entries):
            entry["timestamp"] = (start + step * i).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
            f.write(json.dumps(entry) + "\n")
    return out


def _tail(out: subprocess.CompletedProcess, n: int = 1200) -> str:
    return (out.stdout + out.stderr)[-n:]


@check(STAGE, "real_logs_parse")
def real_logs_parse(ctx):
    """Each request gives one access line, and the CLI reads every line."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    steps = list(rel.notes)
    ok = True
    for name in ("stable", "canary"):
        path = rel.files[f"{name}.access"]
        lines = path.read_text().splitlines()
        out = run([autumn(), "slo", "check", "--log", str(path)], cwd=rel.work,
                  env={"AUTUMN_MANIFEST_DIR": str(GATE_DIR)})
        m = re.search(r"\((\d+) request\(s\)\)", out.stdout)
        parsed = int(m.group(1)) if m else -1
        skipped = "skipped" in out.stdout
        steps.append(f"{name}: {len(lines)} access lines, slo check read {parsed}, "
                     f"skipped lines: {skipped}; counts {rel.counts.get(name)}")
        ok = ok and parsed == len(lines) and not skipped and len(lines) >= 4050
    sample = rel.files["canary.access"].read_text().splitlines()[0]
    steps.append(f"sample line: {sample[:240]}")
    return ok, "\n".join(steps)


@check(STAGE, "verdict_errors_by_route_and_rollback")
def verdict_errors(ctx):
    """Entries 2, 41, 42: the per-route 5xx test names the quiet route, and
    `--rollback` writes the flag that drains the running canary replica."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    rb = rel.rollback
    flag = json.loads(rb["flag"]) if rb["flag"] else {}
    named = "MORE ERRORS: POST /gauge/readings" in rb["report"]
    reason = flag.get("reason", "")
    ok = (rb["exit"] == 2 and named and "POST /gauge/readings" in reason
          and rb["canary_exited"] and rb["canary_code"] == 0 and rb["stable_serves"])
    detail = (f"exit {rb['exit']} (want 2); names POST /gauge/readings: {named}\n"
              f"flag tmp/autumn-canary-rollback.json: {rb['flag']}\n"
              f"canary replica exited: {rb['canary_exited']} code {rb['canary_code']}; "
              f"stable still serves: {rb['stable_serves']}\n{rb['report'][-1900:]}")
    return ok, detail


@check(STAGE, "verdict_errors_boundaries")
def verdict_errors_boundaries(ctx):
    """Entries 2 and 41, boundaries. On the quiet route alone, only
    `--errors` runs the 5xx test, and a passing verdict writes no flag."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    pick = lambda f: _route(f) == "POST /gauge/readings"  # noqa: E731
    base = _filter(rel, "stable.access", "stable.readings.jsonl", pick)
    cand = _filter(rel, "canary.access", "canary.readings.jsonl", pick)
    plain = _verdict(rel, base, cand, "--by-route")
    errors = _verdict(rel, base, cand, "--by-route", "--errors")
    clean = rel.work / "no-rollback"
    clean.mkdir(exist_ok=True)
    same = _verdict(rel, base, base, "--by-route", "--errors", "--rollback", cwd=clean)
    no_flag = not (clean / "tmp" / "autumn-canary-rollback.json").exists()
    plain_text = plain.stdout + plain.stderr
    # Without --errors the 5xx test does not run. In a debug build each
    # 500 also takes tens of milliseconds (AutumnError captures a
    # backtrace), so the latency test alone can fail the route: a finding.
    no_5xx_test = "ERRORS" not in plain_text and "5xx" not in plain_text
    slow_500 = _p50(cand, 500) > 10 * _p50(cand, 201)
    plain_ok = plain.returncode == 0 or (plain.returncode == 2 and slow_500
                                         and "SLOWER: POST /gauge/readings" in plain_text)
    ok = (no_5xx_test and plain_ok and errors.returncode == 2
          and "MORE ERRORS: POST /gauge/readings" in errors.stderr
          and same.returncode == 0 and no_flag)
    return ok, (f"POST /gauge/readings only, without --errors: exit {plain.returncode}, no 5xx "
                f"test: {no_5xx_test}; p50 of the canary's 500s {_p50(cand, 500):.1f} ms vs "
                f"201s {_p50(cand, 201):.1f} ms (debug-build backtrace per AutumnError)\n"
                f"with --errors: exit {errors.returncode} (want 2)\n"
                f"stable against itself with --rollback: exit {same.returncode} (want 0), "
                f"no flag file: {no_flag}\n{_tail(errors, 800)}")


def _p50(path: Path, status: int) -> float:
    """The median latency of the lines of `path` with `status`."""
    ms = sorted(json.loads(l)["fields"]["duration_ms"] for l in path.read_text().splitlines()
                if json.loads(l)["fields"]["status"] == status)
    return ms[len(ms) // 2] if ms else 0.0


@check(STAGE, "rollback_flag_drains_any_replica_in_its_directory")
def rollback_any_replica(ctx):
    """Entry 41, a finding: the rollback flag is per working directory, not
    per cohort. A stable replica (no AUTUMN_CANARY) in the directory where
    the verdict writes the flag drains too: autumn-web arms the flag watch
    on every replica (src/app/shutdown.rs:229-236)."""
    if (skip := _need_cli()):
        return skip
    got = _release(ctx).shared_dir
    ok = got["release"] == "stable" and got["exit"] == 2 and got["drained"] and got["code"] == 0
    return ok, (f"FINDING: a {got['release']} replica in the flag's directory exited "
                f"{got['code']} after `canary verdict --rollback` (exit {got['exit']}); drained: "
                f"{got['drained']}. Run each cohort in its own directory.")


@check(STAGE, "verdict_by_route_latency")
def verdict_by_route_latency(ctx):
    """Entry 42: the slower median under the same p99 is caught on its
    route, after the Bonferroni split; the rare route is listed, not tested."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    text = rel.rollback["report"]
    slower = re.search(r"SLOWER: ([^\n]*)\. Roll back\.", text)
    named = bool(slower) and "GET /trend/{window}" in slower.group(1)
    rare = [l for l in text.splitlines() if "GET /release" in l]
    listed = bool(rare) and "too few" in rare[0]
    split = re.search(r"\d+ test\(s\)[^\n]*Bonferroni\)", text)
    ok = rel.rollback["exit"] == 2 and named and listed and bool(split)
    return ok, (f"SLOWER line: {slower.group(0) if slower else None}\n"
                f"rare route row: {rare[0].strip() if rare else None}\n"
                f"tests: {split.group(0) if split else None}")


@check(STAGE, "verdict_latency")
def verdict_latency(ctx):
    """Entry 39: the whole-distribution test on the slowed route exits 2,
    swapped exits 0, and an unreadable log exits 1."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    pick = lambda f: f["route"] == "/trend/{window}" and f["status"] == 200  # noqa: E731
    base = _filter(rel, "stable.access", "stable.trend.jsonl", pick)
    cand = _filter(rel, "canary.access", "canary.trend.jsonl", pick)
    slow = _verdict(rel, base, cand)
    swapped = _verdict(rel, cand, base)
    missing = _verdict(rel, base, rel.work / "no-such.log")
    ok = (slow.returncode == 2 and "SLOWER" in slow.stderr and swapped.returncode == 0
          and missing.returncode == 1)
    return ok, (f"trend lines: stable→canary exit {slow.returncode} (want 2), swapped exit "
                f"{swapped.returncode} (want 0), missing log exit {missing.returncode} (want 1)\n"
                f"{_tail(slow, 900)}")


@check(STAGE, "logs_triage")
def logs_triage(ctx):
    """Entry 9: the canary's new warning family exits 2 and is named; a
    second stable run with other digits exits 0."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    base = rel.files["stable.events"]
    new = run([autumn(), "logs", "triage", "--log", str(rel.files["canary.events"]),
               "--baseline", str(base)], cwd=rel.work)
    digits = run([autumn(), "logs", "triage", "--log", str(rel.files["stable-2.events"]),
                  "--baseline", str(base)], cwd=rel.work)
    base_lines = base.read_text().splitlines()
    again_lines = rel.files["stable-2.events"].read_text().splitlines()
    differ = sorted(set(again_lines) - set(base_lines)) != []
    ok = new.returncode == 2 and TRIAGE_FAMILY in new.stdout and digits.returncode == 0 and differ
    return ok, (f"canary vs stable: exit {new.returncode} (want 2), names the family: "
                f"{TRIAGE_FAMILY in new.stdout}; stable-2 vs stable: exit {digits.returncode} "
                f"(want 0); stable {len(base_lines)} events, stable-2 {len(again_lines)} events\n"
                f"{_tail(new, 1200)}")


@check(STAGE, "slo_check")
def slo_check(ctx):
    """Entry 3: `slo check` misses `manual-readings` on the canary log
    (exit 2), meets every SLO on the stable log (exit 0), and exits 1 with
    no `[[slo]]`."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    env = {"AUTUMN_MANIFEST_DIR": str(GATE_DIR)}
    canary = run([autumn(), "slo", "check", "--log", str(rel.files["canary.access"])],
                 cwd=rel.work, env=env)
    stable = run([autumn(), "slo", "check", "--log", str(rel.files["stable.access"])],
                 cwd=rel.work, env=env)
    empty = rel.work / "no-slo"
    empty.mkdir(exist_ok=True)
    (empty / "autumn.toml").write_text("# no [[slo]] table\n")
    none = run([autumn(), "slo", "check", "--log", str(rel.files["stable.access"])],
               cwd=empty, env={"AUTUMN_MANIFEST_DIR": str(empty)})
    missed = [l.strip() for l in canary.stdout.splitlines() if "manual-readings" in l]
    ok = (canary.returncode == 2 and stable.returncode == 0 and none.returncode == 1
          and bool(missed) and "missed" in missed[0])
    return ok, (f"canary exit {canary.returncode} (want 2), stable exit {stable.returncode} "
                f"(want 0), no [[slo]] exit {none.returncode} (want 1)\n"
                f"canary row: {missed[0] if missed else None}\n{_tail(canary, 900)}")


@check(STAGE, "slo_replay")
def slo_replay(ctx):
    """Entry 1: the burn-rate replay pages on the canary log and not on the
    stable log. The real run lasts seconds, and the 5 minute short window
    needs 5 minutes, so the real lines are put on a 20 minute grid."""
    if (skip := _need_cli()):
        return skip
    rel = _release(ctx)
    env = {"AUTUMN_MANIFEST_DIR": str(GATE_DIR)}
    real = run([autumn(), "slo", "replay", "--log", str(rel.files["canary.access"])],
               cwd=rel.work, env=env)
    canary = run([autumn(), "slo", "replay", "--log", str(_on_grid(rel, "canary.access"))],
                 cwd=rel.work, env=env)
    stable = run([autumn(), "slo", "replay", "--log", str(_on_grid(rel, "stable.access"))],
                 cwd=rel.work, env=env)
    ok = canary.returncode == 2 and stable.returncode == 0 and real.returncode == 0
    return ok, (f"real canary lines (a few seconds): exit {real.returncode} (want 0: no window "
                f"is covered); the same lines on a {GRID_MINUTES} min grid: exit "
                f"{canary.returncode} (want 2); stable on the grid: exit {stable.returncode} "
                f"(want 0). The grid changes only the timestamps of the real lines.\n"
                f"{_tail(canary, 1000)}")


class Postgres:
    """A throwaway PostgreSQL 16 server. Postgres refuses to run as root, so
    the server runs as the `postgres` user when the drill is root."""

    def __init__(self, work: Path):
        self.dir = work / "pg"
        self.dir.mkdir()
        # The server user must pass through the work directory.
        work.chmod(0o711)
        self.port = free_port()
        self.as_user = ["runuser", "-u", "postgres", "--"] if os.geteuid() == 0 else []
        if self.as_user:
            shutil.chown(self.dir, "postgres")
        data = self.dir / "data"
        out = run([*self.as_user, str(PG_BIN / "initdb"), "-D", str(data), "--auth=trust",
                   "-U", "postgres", "-E", "UTF8"])
        if out.returncode != 0:
            raise RuntimeError(f"initdb: {out.stderr[-800:]}")
        out = run([*self.as_user, str(PG_BIN / "pg_ctl"), "-D", str(data), "-l",
                   str(self.dir / "log"), "-w", "-o",
                   f"-p {self.port} -k {self.dir} -c listen_addresses=127.0.0.1", "start"])
        if out.returncode != 0:
            raise RuntimeError(f"pg_ctl start: {out.stderr[-800:]}")

    def url(self, db: str = "postgres") -> str:
        return f"postgresql://postgres@127.0.0.1:{self.port}/{db}"

    def sql(self, db: str, text: str) -> subprocess.CompletedProcess:
        return run(["psql", self.url(db), "-q", "-v", "ON_ERROR_STOP=1"], input_text=text)

    def stop(self) -> None:
        """Stop the server and delete its data."""
        run([*self.as_user, str(PG_BIN / "pg_ctl"), "-D", str(self.dir / "data"), "-m",
             "fast", "-w", "stop"])
        shutil.rmtree(self.dir, ignore_errors=True)


def _seed(pg: Postgres, db: str, assignments: dict[str, str]) -> None:
    """The experiments migration, the experiment as declared (50/50), and
    the assignments that the real station gave."""
    for step in (f"CREATE DATABASE {db};",):
        out = pg.sql("postgres", step)
        if out.returncode != 0:
            raise RuntimeError(out.stderr)
    if not MIGRATION.exists():
        raise RuntimeError(f"{MIGRATION} is not in the cargo registry")
    out = pg.sql(db, MIGRATION.read_text())
    if out.returncode != 0:
        raise RuntimeError(f"migration: {out.stderr[-800:]}")
    variants = json.dumps([{"name": "control", "weight": 50}, {"name": "compact", "weight": 50}])
    rows = ",\n".join(f"('{EXPERIMENT}', '{actor}', '{variant}')"
                      for actor, variant in sorted(assignments.items()))
    out = pg.sql(db, f"""
INSERT INTO autumn_experiments (name, state, variants)
    VALUES ('{EXPERIMENT}', 'running', '{variants}');
INSERT INTO autumn_experiment_changes (experiment, mutation, actor)
    VALUES ('{EXPERIMENT}', 'created', 'drill');
""")
    if out.returncode != 0:
        raise RuntimeError(out.stderr)
    # A separate statement, so each assignment is later than the change.
    out = pg.sql(db, f"INSERT INTO autumn_experiment_assignments (experiment, actor, variant)"
                     f" VALUES\n{rows};")
    if out.returncode != 0:
        raise RuntimeError(out.stderr)


@check(STAGE, "experiments_srm")
def experiments_srm(ctx):
    """Entry 31: the canary's real form assignments (600/400 against a
    declared 50/50) exit 3; the stable release's (500/500) exit 0."""
    if (skip := _need_cli()):
        return skip
    if not (PG_BIN / "initdb").exists() or shutil.which("psql") is None:
        return SKIP, f"PostgreSQL 16 is not in {PG_BIN}"
    rel = _release(ctx)
    pg = Postgres(rel.work)
    try:
        results = {}
        for name in ("canary", "stable"):
            given = rel.assignments[name]
            split = {v: list(given.values()).count(v) for v in sorted(set(given.values()))}
            _seed(pg, name, given)
            out = run([autumn(), "experiments", "srm", EXPERIMENT, "--settle", "0"],
                      cwd=rel.work, env={"AUTUMN_DATABASE__URL": pg.url(name)})
            results[name] = (out.returncode, split, out.stdout)
        unknown = run([autumn(), "experiments", "srm", "nope", "--settle", "0"],
                      cwd=rel.work, env={"AUTUMN_DATABASE__URL": pg.url("stable")})
    finally:
        pg.stop()
    ok = results["canary"][0] == 3 and results["stable"][0] == 0 and unknown.returncode == 1
    detail = [f"{n}: split {s} exit {c} (want {3 if n == 'canary' else 0})"
              for n, (c, s, _) in results.items()]
    detail.append(f"unknown experiment exit {unknown.returncode} (want 1)")
    detail.append("The assignments are the real stations' answers (x-watershed-variant per "
                  "observer); the drill writes them to Postgres. The station does not use "
                  "autumn_web::experiments: its Postgres store needs the autumn-web features "
                  "`experiments` and `postgres` (libpq built by pq-src), which change the "
                  "autumn-web build of every station and add a second ~1.2 GB autumn-web "
                  "artefact to the shared target.")
    detail.append(results["canary"][2][-700:])
    return ok, "\n".join(detail)


@check(STAGE, "contract_sweep")
def contract_sweep(ctx):
    """R4: the canary feature fails the workspace build and names stage_cm,
    and the release check reports the deploy order (tools/contract_sweep.py)."""
    out = run([sys.executable, str(ROOT / "tools" / "contract_sweep.py")], cwd=ROOT,
              timeout=7200)
    summary = out.stdout.strip().splitlines()
    return out.returncode == 0, "\n".join(summary[-12:]) + ("\n" + out.stderr[-600:]
                                                             if out.returncode else "")
