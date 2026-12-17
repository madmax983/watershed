"""Act 3, the drought: R7 and I-7, through the console, /api and the Unix sockets.

Changelog entries: 27 (install_replication), 28 (replica_bound and coverage),
29 (ShipMode::Log), 30 (LakeFormat and check_identity), 56 (replica_key),
57 (a second, named fleet), 58 (join_ownership), 59 (the fleet registry),
60 (FleetRootShared).

The basin is shared. The takeover check gives the station back before it
returns, so the next stage finds the basin as it was.
"""

from __future__ import annotations

import json
import mmap
import os
import shutil
import subprocess
import time
from pathlib import Path

from .core import ROOT, SKIP, TARGET, check, run, unix_http, wait_for

STATION = "alder"  # a headwater: rain reaches it straight from the console
FLOOD_READINGS = 6  # FLOOD_BURSTS in crates/watershed-confluence/src/drought.rs
# A takeover or a giveback stops a process gracefully (GRACEFUL_STOP, 30 s,
# in crates/watershed-confluence/src/supervisor.rs). The HTTP call waits longer.
HANDOVER_TIMEOUT_S = 75


# What the standby held just before the giveback. A giveback stops the
# standby gracefully, so the restored station must hold all of it.
HANDED_BACK: dict[str, int] = {}


def give_back(basin) -> int:
    """POST the giveback of STATION. Give the HTTP status; 0 when the call
    timed out. The caller then waits for `served_by`, not for this answer."""
    return basin.post(f"/console/stations/{STATION}/giveback", timeout=HANDOVER_TIMEOUT_S)[0]


# The shared target directory is also built from other worktrees. Their
# station binary has no hydro fleet. The drill detects it and says so.
MARKER = b"WATERSHED_HYDRO_ROOT"


def _has_marker(path: Path) -> bool:
    try:
        with path.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
            return m.find(MARKER) >= 0
    except (OSError, ValueError):
        return False


def _shared_bin() -> Path:
    return TARGET / "debug" / "watershed-station"


def _ensure_own_build() -> bool:
    """Build this tree's station binary again if another worktree replaced it.

    Cargo keys a path crate by its path in the workspace, so the worktrees
    share fingerprints. A touch makes cargo see this tree's sources as new.
    """
    if _has_marker(_shared_bin()):
        return True
    (ROOT / "crates" / "watershed-station" / "src" / "lib.rs").touch()
    run(["cargo", "build", "-q", "-p", "watershed-station", "--bin", "watershed-station"],
        cwd=ROOT, env={"CARGO_TARGET_DIR": str(TARGET)}, timeout=2400)
    return _has_marker(_shared_bin())


def _own_bin(ctx) -> Path | None:
    """A private copy of this tree's station binary, taken once."""
    if "act3_bin" not in ctx.notes:
        copy = ctx.work / "bin" / "watershed-station"
        copy.parent.mkdir(parents=True, exist_ok=True)
        if _ensure_own_build():
            shutil.copy2(_shared_bin(), copy)
            ctx.notes["act3_bin"] = copy
        else:
            ctx.notes["act3_bin"] = None
    return ctx.notes["act3_bin"]


def _replaced() -> str | None:
    """Why the supervisor cannot restart a station of this tree, or None."""
    if _has_marker(_shared_bin()):
        return None
    return (f"{_shared_bin()} was rebuilt from another worktree (no {MARKER.decode()}); "
            "the supervisor would start a station without the hydro fleet")


def _ledger(basin, slug: str = STATION) -> dict:
    status, _, body = basin.get("/api/coverage")
    if status != 200:
        raise RuntimeError(f"/api/coverage answered {status}")
    return json.loads(body).get(slug, {})


def _present(ledger: dict, word: str) -> set[str]:
    return {r["id"] for r in ledger.get("readings", {}).values()
            if r["present"] and r["last"] == word}


def _ever_covered(ledger: dict) -> set[str]:
    return {r["id"] for r in ledger.get("readings", {}).values() if r["ever_covered"]}


def _station_socket(basin, name: str) -> str:
    return basin.plan()[name]["socket"]


def _station_coverage(basin, name: str) -> dict:
    status, _, body = unix_http(_station_socket(basin, name), "GET", "/coverage")
    if status != 200:
        raise RuntimeError(f"{name} /coverage answered {status}")
    return json.loads(body)


def _cargo_test(test: str, filt: str | None = None) -> subprocess.CompletedProcess:
    cmd = ["cargo", "test", "-q", "-p", "watershed-station", "--test", test]
    if filt:
        cmd += ["--", filt]
    return run(cmd, cwd=ROOT, env={"CARGO_TARGET_DIR": str(TARGET)}, timeout=2400)


def _tail(out: subprocess.CompletedProcess, n: int = 500) -> str:
    return (out.stdout + out.stderr)[-n:]


@check("act3", "health_shows_both_fleets", needs_basin=True)
def health_shows_both_fleets(ctx):
    """Entries 27, 57: a real boot installs replication for the hydro fleet; health shows it."""
    basin = ctx.need_basin()
    _own_bin(ctx)
    sock = _station_socket(basin, STATION)

    def both():
        status, _, body = unix_http(sock, "GET", "/actuator/health")
        text = body.decode()
        return status == 200 and "replication:fleet:hydro" in text and '"replication:fleet"' in text

    ok = wait_for("both fleets in health", both, 90)
    _, _, body = unix_http(sock, "GET", "/actuator/health")
    keys = [k for k in ("replication:fleet:hydro", '"replication:fleet"', "sqlite-replication")
            if k in body.decode()]
    return ok, f"replication checks={keys}"


@check("act3", "flood_is_pending_then_covered", needs_basin=True)
def flood_is_pending_then_covered(ctx):
    """Entry 28: a commit is Pending, then Covered once the replica bound passes it."""
    basin = ctx.need_basin()
    if not wait_for("the store", lambda: _ledger(basin)["ready"] is True, 90):
        return False, f"the store did not open: {_ledger(basin).get('detail')}"
    before = set(_ledger(basin).get("readings", {}))
    seen_pending: set[str] = set()
    # A ship tick can pass a flood before the first read. Read the station
    # straight away and often; flood again, at most three times, until one
    # reading is seen pending. tests/store.rs proves the order without a race.
    for _ in range(3):
        status, _, _ = basin.post("/console/flood")
        if status != 200:
            return False, f"/console/flood answered {status}"
        end = time.monotonic() + 1.0
        while time.monotonic() < end and not seen_pending:
            report = _station_coverage(basin, STATION)
            seen_pending |= {r["id"] for r in report["readings"] if r["coverage"] == "pending"}
        if seen_pending:
            break

    def covered():
        led = _ledger(basin)
        new = set(led.get("readings", {})) - before
        return len(new) >= FLOOD_READINGS and new <= _present(led, "covered")

    ok = wait_for("the flood covered", covered, 60)
    led = _ledger(basin)
    new = set(led.get("readings", {})) - before
    bound = _station_coverage(basin, STATION)["bound"]
    return ok and bool(seen_pending), (f"new={len(new)} pending_at_once={len(seen_pending)} "
                                       f"covered={len(new & _present(led, 'covered'))} bound={bound}")


@check("act3", "replica_keys_follow_the_template", needs_basin=True)
def replica_keys(ctx):
    """Entries 56, 57: the hydro fleet ships under fleets/hydro, keyed {base}/stations/{tenant}."""
    basin = ctx.need_basin()
    replicas = basin.run_dir / "data" / "replicas"

    def hydro_paths() -> list[str]:
        return [str(p.relative_to(replicas)) for p in replicas.rglob("*")
                if p.is_dir() and p.name == STATION and p.parent.name == "stations"
                and "fleets/hydro" in str(p)]

    ok = wait_for("a hydro replica of the station", lambda: bool(hydro_paths()), 60)
    default = [str(p.relative_to(replicas)) for p in replicas.rglob(STATION)
               if p.is_dir() and "fleets" not in str(p.relative_to(replicas))]
    return ok, f"hydro={hydro_paths()[:2]} default={default[:2]}"


@check("act3", "takeover_keeps_every_covered_reading", needs_basin=True)
def takeover(ctx):
    """R7, I-7, entries 28, 29, 58: kill -9 in a flood; the standby serves every covered reading."""
    basin = ctx.need_basin()
    if not _ensure_own_build():
        return False, _replaced()
    if not wait_for("the store", lambda: _ledger(basin)["ready"] is True, 90):
        return False, "the store is not open"
    basin.post("/console/flood")
    if not wait_for("a covered flood", lambda: not _present(_ledger(basin), "pending")
                    and _present(_ledger(basin), "covered"), 60):
        return False, "the first flood was not covered"
    covered = _ever_covered(_ledger(basin))
    hydro_before = _station_coverage(basin, STATION)["hydro_rows"]
    counted_at_ns = time.time_ns()

    def hydro_shipped():
        bound = _station_coverage(basin, STATION).get("hydro_bound")
        return bool(bound) and bound["through_ns"] >= counted_at_ns

    # I-7 is about shipped rows. Log mode ships on its own timer (F-33), so
    # wait until the hydro bound passes the moment of the count.
    if not wait_for("the hydro rows to ship", hydro_shipped, 60):
        return False, f"the hydro bound did not pass the count of {hydro_before} rows"
    epoch_before = _ledger(basin).get("epoch")
    basin.post("/console/flood")
    status, _, page = basin.post(f"/console/stations/{STATION}/takeover",
                                 timeout=HANDOVER_TIMEOUT_S)
    if status != 200:
        return False, f"takeover answered {status}: {page[:200]!r}"
    detail = {"console_says_standby": b"served by standby" in page}
    try:
        started = time.monotonic()

        def served():
            led = _ledger(basin)
            return led["served_by"] == "standby" and led["ready"] and \
                not _present(led, "pending") and covered <= _present(led, "stale")

        ok = wait_for("the standby to serve every covered reading", served, 90)
        detail["takeover_s"] = round(time.monotonic() - started, 1)
        led = _ledger(basin)
        standby = _station_coverage(basin, "standby")
        detail.update(
            covered_before=len(covered),
            back_and_stale=len(covered & _present(led, "stale")),
            lost=led.get("lost", []),
            broken=led.get("broken", []),
            epoch_before=epoch_before,
            hydro_rows=(hydro_before, standby["hydro_rows"]),
        )
        _, _, panel = basin.get("/console/coverage")
        lost_shown = not led.get("lost") or b"lost" in panel
        detail["lost_shown"] = lost_shown
        ok = ok and not led.get("broken") and lost_shown and standby["hydro_rows"] >= hydro_before
        # A new reading of the new epoch is covered.
        basin.post("/console/flood")
        newer = wait_for("a covered reading of the new epoch", lambda: any(
            r["present"] and r["last"] == "covered" and r["epoch"] > (epoch_before or 0)
            for r in _ledger(basin)["readings"].values()), 60)
        detail["new_epoch_covered"] = newer
        detail["epoch_after"] = _ledger(basin).get("epoch")
        return ok and newer, detail
    finally:
        detail["binary_replaced_during_check"] = _replaced()
        _ensure_own_build()
        served_covered = _ever_covered(_ledger(basin))
        try:
            before = _station_coverage(basin, "standby")
            HANDED_BACK.update(total=before["total"], hydro_rows=before["hydro_rows"])
        except (RuntimeError, OSError, ValueError) as err:
            detail["standby_before_giveback"] = str(err)
        detail["giveback_status"] = give_back(basin)
        back = wait_for("the station back", lambda: _ledger(basin)["served_by"] == STATION
                        and _ledger(basin)["ready"]
                        and served_covered <= _present(_ledger(basin), "stale"), 120)
        flowing = wait_for("flowing", lambda: basin.report()["stations"][STATION]["state"]
                           == "flowing", 60)
        detail["giveback"] = back and flowing
        detail["broken_after_giveback"] = _ledger(basin).get("broken", [])


@check("act3", "giveback_restores_the_station", needs_basin=True)
def giveback(ctx):
    """R7 on the way back: the station restores both fleets; nothing covered is lost."""
    basin = ctx.need_basin()
    led = _ledger(basin)
    if led.get("served_by") != STATION:
        return False, f"the station is still served by {led.get('served_by')}"
    status, _, body = unix_http(_station_socket(basin, STATION), "GET", "/coverage")
    if status != 200:
        return False, f"/coverage answered {status}; {_replaced() or 'the binary is this tree'}"
    report = json.loads(body)
    return giveback_verdict(report, led, HANDED_BACK)


def giveback_verdict(report: dict, led: dict, handed: dict) -> tuple[bool, str]:
    """The restored station holds every row the standby held in both fleets.

    Not `hydro_rows >= total`: the takeover kills the station, and rows the
    hydro log did not ship yet are lost while the default fleet kept them.
    They were pending, not covered, so the loss is allowed (I-7).
    """
    if not handed:
        return False, "the standby's counts before the giveback are not known"
    ok = (report["ready"] and not led.get("broken")
          and report["total"] >= handed["total"]
          and report["hydro_rows"] >= handed["hydro_rows"])
    return ok, (f"ready={report['ready']} total={report['total']} (standby had "
                f"{handed['total']}) hydro_rows={report['hydro_rows']} (standby had "
                f"{handed['hydro_rows']}) broken={led.get('broken')} "
                f"lost={len(led.get('lost', []))}")


@check("act3", "console_colours_each_reading", needs_basin=True)
def console_colours(ctx):
    """Point 3: solid = covered, dashed = pending, gone = lost, on the console."""
    basin = ctx.need_basin()
    status, _, page = basin.get("/console")
    led = _ledger(basin)
    if not led.get("readings"):
        return False, f"the ledger of {STATION} has no readings: {led}"
    _, _, panel = basin.get("/console/coverage")
    want = {"reading-solid": bool(_present(led, "covered") or _present(led, "stale")),
            "reading-gone": bool(led.get("lost"))}
    shown = {cls: cls.encode() in panel for cls in want}
    # A flood makes readings pending for up to one ship interval, and the
    # console polls every 0.5 s. Poll the panel; flood at most three times.
    dashed = False
    for _ in range(3):
        if basin.post("/console/flood")[0] != 200:
            break
        dashed = wait_for("a dashed reading", lambda: b"reading-dashed"
                          in basin.get("/console/coverage")[2], 3, 0.05)
        if dashed:
            break
    shown["reading-dashed"] = dashed
    ok = status == 200 and b'id="coverage"' in page and dashed and all(
        shown[c] for c, needed in want.items() if needed)
    return ok, f"wanted={want} shown={shown}"


@check("act3", "second_fleet_on_one_root_is_refused", needs_basin=True)
def fleet_root_shared(ctx):
    """Entry 60: a second fleet on the fleet root fails boot with FleetRootShared."""
    basin = ctx.need_basin()
    binary = _own_bin(ctx)
    if binary is None:
        return False, _replaced()
    env = {k: v for k, v in os.environ.items() if not k.startswith("AUTUMN_")}
    env.update(basin.env_file(STATION))
    # Own volume, socket and port: the running station is not touched.
    work = ctx.work / "shared-root"
    work.mkdir(parents=True, exist_ok=True)
    env["AUTUMN_DATABASE__FLEET__ROOT"] = str(work / "fleet")
    env["WATERSHED_HYDRO_ROOT"] = str(work / "fleet")
    env["AUTUMN_DATABASE__URL"] = f"sqlite://{work / 'control.db'}"
    env["AUTUMN_REPLICATION__PATH"] = str(work / "replicas")
    env["AUTUMN_SERVER__UNIX_SOCKET"] = str(work / "s.sock")
    env["AUTUMN_IROH__BIND_ADDR"] = "127.0.0.1:0"
    env["AUTUMN_CLUSTER__ENABLED"] = "false"
    log = work / "station.log"
    with log.open("w") as out:
        proc = subprocess.Popen([str(binary)], env=env, stdout=out,
                                stderr=subprocess.STDOUT, cwd=work)
        try:
            code = proc.wait(timeout=90)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            return False, "the station did not exit"
    text = log.read_text()
    ok = code == 1 and "FleetRootShared" in text
    line = next((l for l in text.splitlines() if "FleetRootShared" in l), text[-300:])
    return ok, f"exit={code} {line[:400]}"


@check("act3", "framework_tests_hydro_engine")
def hydro_tests(ctx):
    """Entries 29, 30, 56: Log mode ship and restore, LakeFormat, check_identity, the key template."""
    out = _cargo_test("hydro")
    return out.returncode == 0, _tail(out)


@check("act3", "framework_tests_fleet_registry_and_ownership")
def fleet_tests(ctx):
    """Entries 27, 58, 59: install_replication bounds, join_ownership, the fleet registry."""
    out = _cargo_test("fleets")
    return out.returncode == 0, _tail(out)


@check("act3", "framework_follows_the_coverage_model")
def model_tests(ctx):
    """I-7, entry 28: proptest binds basin::coverage to the framework's Coverage."""
    out = _cargo_test("store")
    return out.returncode == 0, _tail(out)


@check("act3", "coverage_model_verifies")
def verus(ctx):
    """V-1 (verus/src/coverage.rs) verifies when Verus is on PATH. CI runs it."""
    if shutil.which("verus") is None:
        return SKIP, "verus is not on PATH; the CI job 'Verus models V-1 to V-3' runs it"
    out = run([str(ROOT / "tools" / "verus.sh")], cwd=ROOT, timeout=1800)
    return out.returncode == 0, (out.stdout + out.stderr)[-400:]
