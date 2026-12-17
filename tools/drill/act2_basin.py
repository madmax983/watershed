"""Act 2, the basin: R1, R2, R3 and I-3, through the console and the CLI."""

from __future__ import annotations

import json
import os
import subprocess

from .core import (ROOT, SKIP, TARGET, autumn, check, free_port, http, run, unix_http, wait_for,
                   watch_output)

MEMBERS = 8  # six stations, the standby and the confluence
STATION_VIEWS = 6  # the stations that serve /basin


def _stations(basin) -> dict[str, dict]:
    return basin.report()["stations"]


def _member_views(basin, standby: bool = False) -> dict[str, dict]:
    """Each station's own /basin view (and the standby's), over its Unix socket.

    A member that does not answer 200 has no entry.
    """
    skip = {"stranger"} if standby else {"stranger", "standby"}
    views = {}
    for name, entry in basin.plan().items():
        if entry.get("socket") and name not in skip:
            status, _, body = unix_http(entry["socket"], "GET", "/basin")
            if status == 200:
                views[name] = json.loads(body)
    return views


def _station_views(basin) -> dict[str, dict]:
    """Each station's own /basin view, read over its Unix socket."""
    return _member_views(basin)


@check("act2", "console_shows_six_stations_and_standby", needs_basin=True)
def console_shows(ctx):
    """R1: one command starts the basin; the console shows six stations and the standby."""
    basin = ctx.need_basin()

    def flowing():
        stations = _stations(basin)
        return len(stations) == 6 and all(s["state"] == "flowing" for s in stations.values()) \
            and basin.report()["standby"] is not None

    ok = wait_for("six flowing stations", flowing, 120)
    # The standby answers some time after it starts: poll the page.
    shown = wait_for("the console with the standby", lambda: _console_complete(basin), 60)
    status, _, page = basin.get("/console")
    return ok and shown, (f"stations={sorted(_stations(basin))} console={status} "
                          f"{_console_parts(page)}")


def _console_parts(page: bytes) -> dict[str, int | bool]:
    """What R1 reads in the console HTML (crates/watershed-ui console.rs, river_map.rs)."""
    return {
        "stations": page.count(b'class="station'),
        "standby": b'id="standby"' in page,
        "standing_by": b"Standby: standing by" in page,
        "restart_controls": page.count(b'/restart"'),
    }


def _console_complete(basin) -> bool:
    status, _, page = basin.get("/console")
    parts = _console_parts(page)
    return status == 200 and parts["stations"] >= 6 and parts["standby"] \
        and parts["standing_by"] and parts["restart_controls"] == 6


@check("act2", "every_member_sees_eight", needs_basin=True)
def every_member_sees_eight(ctx):
    """Entry 16: every member's view lists all eight members."""
    basin = ctx.need_basin()

    def all_eight():
        views = _station_views(basin)
        return len(views) == STATION_VIEWS and all(len(v["members"]) == MEMBERS
                                                   for v in views.values())

    ok = wait_for("eight members everywhere", all_eight, 90)
    return ok, {k: len(v["members"]) for k, v in _station_views(basin).items()}


@check("act2", "total_converges_and_never_decreases", needs_basin=True)
def total_converges(ctx):
    """R3, I-2: the same total on every station after quiet; it never decreases."""
    basin = ctx.need_basin()
    seen: dict[str, int] = {}
    decreased = []

    def sample():
        for name, view in _station_views(basin).items():
            if view["total"] < seen.get(name, 0):
                decreased.append((name, seen[name], view["total"]))
            seen[name] = view["total"]
        return seen

    before = max(sample().values(), default=0)
    for _ in range(3):
        status, _, _ = basin.post("/console/rain")
        if status != 200:
            return False, f"rain answered {status}"
        sample()

    def converged():
        totals = set(sample().values())
        return len(seen) == STATION_VIEWS and len(totals) == 1 and min(totals) > before

    ok = wait_for("one total", converged, 60) and not decreased
    return ok, f"before={before} totals={seen} decreased={decreased}"


def _node(member: str) -> str:
    """The node id of a member row "<cluster node id> <status>"."""
    return member.split(" ", 1)[0]


def stranger_verdict(report: dict, views: dict[str, dict]) -> tuple[bool, str]:
    """R2, I-1: judge the stranger from every member's side.

    Each member with a log counts a refusal. The six stations, the standby
    and the confluence each see eight members, and none of them is the
    stranger (its node id is "stranger").
    """
    counts = report.get("refusals", {})
    refused = (bool(report.get("stranger_running")) and len(counts) == MEMBERS - 1
               and all(n > 0 for n in counts.values()))
    seen = {**views, "confluence": {"members": report.get("members", [])}}
    leaked = sorted(n for n, v in seen.items() if any(_node(m) == "stranger" for m in v["members"]))
    sizes = {n: len(v["members"]) for n, v in seen.items()}
    answered = len(views) == STATION_VIEWS + 1 and "standby" in views
    eight = all(n == MEMBERS for n in sizes.values())
    return (refused and answered and eight and not leaked,
            f"refusals={counts} leaked={leaked} members={sizes} answered={sorted(views)}")


@check("act2", "stranger_is_refused_and_counted", needs_basin=True)
def stranger_refused(ctx):
    """R2, I-1, entry 17: every member refuses the stranger and counts it; it never joins."""
    basin = ctx.need_basin()
    status, _, _ = basin.post("/console/stranger")
    if status != 200:
        return False, f"/console/stranger answered {status}"

    def judged() -> tuple[bool, str]:
        return stranger_verdict(basin.report(), _member_views(basin, standby=True))

    ok = wait_for("a counted refusal and eight members on every member", lambda: judged()[0], 60)
    verdict, detail = judged()
    return ok and verdict, detail


CLIENT_GATE = "is not a peer this app named"


@check("act2", "call_to_unlisted_peer_fails", needs_basin=True)
def unlisted_dial(ctx):
    """I-3, entry 20: a station's call to a listed peer works; to the stranger it
    fails in the client, before anything leaves."""
    basin = ctx.need_basin()
    stations = sorted(_stations(basin))
    a, b = stations[0], stations[1]
    _, _, good = basin.post("/api/dial", json.dumps({"from": a, "to": b}))
    _, _, bad = basin.post("/api/dial", json.dumps({"from": a, "to": "stranger"}))
    good_ok = json.loads(good).get("ok") is True
    refused = json.loads(bad)
    gate = refused.get("ok") is False and CLIENT_GATE in str(refused.get("detail", ""))
    return good_ok and gate, f"listed={good!r} stranger={bad!r}"


def _doctor(env: dict[str, str], cwd) -> subprocess.CompletedProcess:
    clean = {k: v for k, v in os.environ.items() if not k.startswith("AUTUMN_")}
    clean.update(env)
    return subprocess.run([autumn(), "doctor"], cwd=cwd, env=clean, capture_output=True,
                          text=True, timeout=120, check=False)


@check("act2", "doctor_passes_iroh_and_fails_without_allowed_peers", needs_basin=True)
def doctor(ctx):
    """Entries 14, 19: autumn doctor passes the iroh check; it fails with no allowed_peers."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    basin = ctx.need_basin()
    station = sorted(_stations(basin))[0]
    env = basin.env_file(station)
    env.pop("AUTUMN_SERVER__UNIX_SOCKET", None)
    env["AUTUMN_SERVER__PORT"] = str(free_port())
    cwd = ROOT / "crates" / "watershed-station"
    good = _doctor(env, cwd)
    bad_env = {k: v for k, v in env.items() if k != "AUTUMN_IROH__ALLOWED_PEERS"}
    bad = _doctor(bad_env, cwd)
    iroh_ok = [line for line in good.stdout.splitlines() if "iroh" in line and "✅" in line]
    iroh_bad = [line for line in bad.stdout.splitlines() if "allowed_peers" in line]
    ok = good.returncode == 0 and iroh_ok and bad.returncode == 1 and iroh_bad
    return bool(ok), f"good={good.returncode} {iroh_ok[:1]} bad={bad.returncode} {iroh_bad[:1]}"


@check("act2", "iroh_id_matches_plan", needs_basin=True)
def iroh_id(ctx):
    """Entry 22: autumn iroh id prints the id the plan gave the operator key."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    op = ctx.need_basin().plan()["operator"]
    out = run([autumn(), "iroh", "id", "--iroh-key", op["key_path"]])
    return out.returncode == 0 and op["id"] in out.stdout, out.stdout.strip()[:300]


@check("act2", "iroh_forward_reaches_actuator", needs_basin=True)
def iroh_forward(ctx):
    """Entries 11, 23: autumn iroh forward reaches a station; the station sees the operator id."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    basin = ctx.need_basin()
    plan = basin.plan()
    station = sorted(_stations(basin))[0]
    port = free_port()
    log = (ctx.work / "forward.log").open("w")
    proc = subprocess.Popen([autumn(), "iroh", "forward", plan[station]["dial"], "--listen",
                             f"127.0.0.1:{port}", "--iroh-key", plan["operator"]["key_path"]],
                            stdout=log, stderr=subprocess.STDOUT)
    try:
        addr = f"127.0.0.1:{port}"
        healthy = wait_for("forward", lambda: http("GET", addr, "/actuator/health")[0] == 200, 60)
        _, _, who = http("GET", addr, "/whoami")
        ok = healthy and plan["operator"]["id"] in who.decode()
        return ok, f"health={healthy} whoami={who[:120]!r}"
    finally:
        proc.terminate()
        proc.wait(timeout=10)


@check("act2", "export_over_iroh", needs_basin=True)
def export_iroh(ctx):
    """Entry 24: autumn export reads a station's actuator over iroh."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    basin = ctx.need_basin()
    plan = basin.plan()
    station = sorted(_stations(basin))[0]
    target = ctx.work / "diag.json"
    out = run([autumn(), "export", "--url", f"iroh://{plan[station]['dial']}",
               "--iroh-key", plan["operator"]["key_path"], "--output", str(target)], timeout=120)
    try:
        keys = set(json.loads(target.read_text()))
    except (OSError, json.JSONDecodeError):
        return False, f"exit={out.returncode} {out.stdout[:200]} {out.stderr[-300:]}"
    return out.returncode == 0 and {"health", "metrics"} <= keys, f"keys={sorted(keys)}"


@check("act2", "monitor_over_iroh", needs_basin=True)
def monitor_iroh(ctx):
    """Entry 24: autumn monitor starts on an iroh:// URL and draws a station's health."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    if run(["which", "script"]).returncode != 0:
        return SKIP, "no `script` command to give the TUI a terminal"
    basin = ctx.need_basin()
    plan = basin.plan()
    station = sorted(_stations(basin))[0]
    cmd = (f"stty cols 160 rows 48; {autumn()} monitor --url iroh://{plan[station]['dial']} "
           f"--iroh-key {plan['operator']['key_path']}")
    env = dict(os.environ, TERM="xterm-256color", COLUMNS="160", LINES="48")
    seen, text, proc = watch_output(["script", "-qfec", cmd, "/dev/null"], ctx.work / "monitor.log",
                                    ["Overview", "Uptime"], deadline=90, env=env)
    return seen, f"exit={proc.returncode} text={' '.join(text.split())[:300]!r}"


@check("act2", "kill_marks_dry_and_restart_flows", needs_basin=True)
def kill_and_restart(ctx):
    """Console controls: kill marks the reach dry; restart makes it flow again."""
    basin = ctx.need_basin()
    station = sorted(_stations(basin))[-1]
    if basin.post(f"/console/stations/{station}/kill")[0] != 200:
        return False, "kill refused"
    dry = wait_for("dry", lambda: _stations(basin)[station]["state"] == "dry", 30)
    _, _, page = basin.get("/console/map")
    shown = b"dry since" in page
    basin.post(f"/console/stations/{station}/restart")
    back = wait_for("flowing", lambda: _stations(basin)[station]["state"] == "flowing", 120)
    return dry and shown and back, f"dry={dry} shown={shown} flowing={back}"


@check("act2", "nat_standin_tcp_stays_alone")
def nat_standin(ctx):
    """Act 2 first failure: on TCP an undialable station stays at one member; iroh converges."""
    out = run(["cargo", "test", "-q", "-p", "watershed-confluence", "--test", "nat_standin"],
              cwd=ROOT, env={"CARGO_TARGET_DIR": str(TARGET)}, timeout=1800)
    return out.returncode == 0, (out.stdout + out.stderr)[-600:]
