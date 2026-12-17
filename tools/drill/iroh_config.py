"""The iroh ride-alongs: config forms, keys, doctor, the cluster on iroh, the gateway, R14.

Each check names the 0.12.0 changelog entries it covers.
Entries 11, 20, 22, 23 and 24 are in act2_basin.py.
"""

from __future__ import annotations

import atexit
import json
import os
import re
import shutil
import signal
import socket
import stat
import subprocess
import tempfile
from pathlib import Path

from .core import (SKIP, TARGET, autumn, cargo, check, clean_env, free_port, http,
                   registry_crate, run, unix_http, wait_for)

AUTUMN_WEB_SRC = registry_crate("autumn-web-0.12.0")
# The CLI crate is installed, not in the registry; read from its 0.12.0 source.
NO_FEATURE_CITE = ("autumn-cli 0.12.0 src/iroh.rs:40 NO_FEATURE; returned at :270 (run, every iroh command) "
                   "and :343 (local_url, iroh:// URLs) without the `iroh` feature")
SECRET = "watershed-iroh-drill-secret-32b!"
SIGNING = "0123456789abcdef0123456789abcdef"
MEMBERS = 8  # six stations, the standby and the confluence
HEX64 = re.compile(r"\b[0-9a-f]{64}\b")


def _suite(module: str):
    """Run one module of the station's iroh_cluster test binary."""
    out = cargo(["test", "-q", "-p", "watershed-station", "--test", "iroh_cluster", "--", module])
    passed = re.findall(r"test result: ok\. (\d+) passed", out.stdout)
    tail = "" if out.returncode == 0 else (out.stdout[-800:] + out.stderr[-800:])
    ok = out.returncode == 0 and passed and int(passed[0]) > 0
    return bool(ok), f"exit={out.returncode} passed={passed} {tail}"


def _key_id(key: Path) -> str | None:
    """`autumn iroh id` for `key` (made on first use)."""
    out = run([autumn(), "iroh", "id", "--iroh-key", str(key)])
    found = HEX64.search(out.stdout)
    return found.group(0) if out.returncode == 0 and found else None


def _station_env(key: Path, udp: int, sock: Path, extra: dict[str, str]) -> dict[str, str]:
    env = clean_env("AUTUMN_", "WATERSHED_")
    env.update({
        "AUTUMN_IROH__ENABLED": "true",
        "AUTUMN_IROH__SECRET_KEY_PATH": str(key),
        "AUTUMN_IROH__BIND_ADDR": f"127.0.0.1:{udp}",
        "AUTUMN_IROH__RELAY": "disabled",
        "AUTUMN_IROH__ADDRESS_LOOKUP": "static",
        "AUTUMN_SERVER__UNIX_SOCKET": str(sock),
        "WATERSHED_SLUG": "cedar",
    })
    env.update(extra)
    return env


def _free_udp() -> int:
    """A free loopback UDP port."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


@check("iroh", "relay_and_lookup_config_forms")
def config_forms(ctx):
    """Entries 12, 13: [iroh] relay and address_lookup forms, their errors, and the env overrides.

    Boundary: an http relay needs allow_http_relay. Findings pinned: an
    invalid AUTUMN_IROH__RELAY is ignored; an empty seed list is one blank seed.
    """
    return _suite("config::")


@check("iroh", "key_file_mode_and_identity")
def key_suite(ctx):
    """Entry 15: a new key is 0600 in a 0700 dir; a readable key is refused unless opted in."""
    return _suite("key::")


@check("iroh", "cli_key_mode")
def cli_key(ctx):
    """Entry 15 through the CLI: `autumn iroh id` makes a 0600 key; a 0644 key is refused."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    work = Path(tempfile.mkdtemp(prefix="iroh-key-", dir=ctx.work))
    key = work / "d" / "cli.key"
    first = _key_id(key)
    again = _key_id(key)
    modes = (oct(stat.S_IMODE(key.stat().st_mode)), oct(stat.S_IMODE(key.parent.stat().st_mode))) \
        if key.exists() else None
    key.chmod(0o644)
    loose = run([autumn(), "iroh", "id", "--iroh-key", str(key)])
    said = (loose.stdout + loose.stderr).strip()
    ok = (first is not None and first == again and modes == ("0o600", "0o700")
          and loose.returncode != 0 and ("644" in said or "mode" in said))
    return ok, f"id stable={first == again} modes={modes} 0644 exit={loose.returncode} {said[:200]!r}"


def _doctor(work: Path, extra: dict[str, str]) -> tuple[int, int, dict]:
    """`autumn doctor --json` and `--json --strict` in a bare project. Returns exits and iroh."""
    env = clean_env("AUTUMN_")
    env.update({
        "AUTUMN_SECURITY__SIGNING_SECRET": SIGNING,
        "AUTUMN_SERVER__PORT": str(free_port()),
        "AUTUMN_IROH__ENABLED": "true",
        "AUTUMN_IROH__SECRET_KEY_PATH": str(work / "k.key"),
    })
    env.update(extra)
    plain = _run_env([autumn(), "doctor", "--json"], work, env)
    strict = _run_env([autumn(), "doctor", "--json", "--strict"], work, env)
    try:
        checks = {c["name"]: c for c in json.loads(plain.stdout)["checks"]}
    except (json.JSONDecodeError, KeyError):
        return plain.returncode, strict.returncode, {"status": "unparsed", "detail": plain.stdout[:200]}
    others = [n for n, c in checks.items() if n != "iroh" and c["status"] != "pass"]
    iroh = dict(checks.get("iroh", {"status": "missing"}))
    iroh["others"] = others
    return plain.returncode, strict.returncode, iroh


def _run_env(cmd, cwd, env):
    """Run with exactly `env` (core.run merges into os.environ, which may hold AUTUMN_*)."""
    try:
        return subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True,
                              timeout=120, check=False)
    except subprocess.TimeoutExpired:
        return subprocess.CompletedProcess(cmd, 124, "", "timeout")


@check("iroh", "doctor_reports_iroh_and_cluster_risks")
def doctor(ctx):
    """Entries 14, 19: doctor's iroh check states relay, lookup and key; it warns or fails on risks.

    accept_any_iroh_peer and a seedless cluster warn (exit 1 only with --strict);
    serve_app without allowed_peers and an http relay fail (exit 1).
    Finding: an invalid env relay is ignored, so doctor passes on the TOML relay.
    """
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    work = Path(tempfile.mkdtemp(prefix="iroh-doctor-", dir=ctx.work))
    (work / "autumn.toml").write_text(
        '[server]\nhost = "127.0.0.1"\n\n[security.trusted_hosts]\nhosts = ["localhost"]\n')
    (work / "deny.toml").write_text("[advisories]\n")
    cluster = {"AUTUMN_CLUSTER__ENABLED": "true", "AUTUMN_CLUSTER__SECRET": SECRET,
               "AUTUMN_CLUSTER__TRANSPORT": "iroh"}
    cases = {
        "baseline": ({}, (0, 0, "pass", "relay = disabled")),
        "accept any peer": ({**cluster, "AUTUMN_CLUSTER__SEED_PEERS": "a" * 64 + "@127.0.0.1:1",
                             "AUTUMN_CLUSTER__ACCEPT_ANY_IROH_PEER": "true"},
                            (0, 1, "warn", "accepts any iroh peer")),
        "no seeds": (cluster, (0, 1, "warn", "admits no iroh peer")),
        "serve_app without peers": ({"AUTUMN_IROH__SERVE_APP": "true"},
                                    (1, 1, "fail", "serve_app needs allowed_peers")),
        "http relay": ({"AUTUMN_IROH__RELAY": "http://relay.local"},
                       (1, 1, "fail", "relay")),
        "http relay, opted in": ({"AUTUMN_IROH__RELAY": "http://relay.local",
                                  "AUTUMN_IROH__ALLOW_HTTP_RELAY": "true"},
                                 (0, 0, "pass", "relay = custom")),
        "n0 relay": ({"AUTUMN_IROH__RELAY": "n0"}, (0, 0, "pass", "relay = n0")),
        "invalid env relay (finding)": ({"AUTUMN_IROH__RELAY": "n0,https://x.example"},
                                        (0, 0, "pass", "relay = disabled")),
    }
    bad, seen = [], {}
    for name, (extra, (want_plain, want_strict, want_status, want_text)) in cases.items():
        plain, strict, iroh = _doctor(work, extra)
        seen[name] = (plain, strict, iroh.get("status"))
        if (plain, strict, iroh.get("status")) != (want_plain, want_strict, want_status) \
                or want_text not in iroh.get("detail", "") or iroh.get("others"):
            bad.append((name, plain, strict, iroh))
    return not bad, f"bad={bad}" if bad else f"all {len(cases)} cases: {seen}"


@check("iroh", "zero_rtt_is_not_sent")
def zero_rtt(ctx):
    """Entry 18: the endpoint keeps no TLS tickets, so it sends no 0-RTT.

    Source only: the wire cannot show a refused 0-RTT here. Finding: the
    endpoint still accepts 0-RTT that another client sends (doc comment).
    """
    src = AUTUMN_WEB_SRC / "src" / "iroh.rs"
    if not src.exists():
        return SKIP, f"{src} is not in the cargo registry"
    lines = src.read_text().splitlines()
    tickets = [i + 1 for i, l in enumerate(lines) if "max_tls_tickets(0)" in l]
    accepts = [i + 1 for i, l in enumerate(lines) if "0-RTT" in l and "accept" in l.lower()]
    ok = bool(tickets)
    return ok, f"iroh.rs max_tls_tickets(0) at {tickets}; accepts 0-RTT noted at {accepts} (source only)"


@check("iroh", "cluster_admission_and_shared_total")
def admission(ctx):
    """Entries 16, 17: known-peer admission refuses a stranger (logged); members share a total.

    The reason="sender" counter is published at 0. accept_any_iroh_peer lets
    a stranger in; a node with no seeds refuses every joiner.
    """
    return _suite("admission::")


@check("iroh", "gateway_to_one_peer")
def gateway(ctx):
    """Entry 21: Gateway forwards to one peer; it refuses cross-site requests and unlisted callers."""
    return _suite("gateway::")


@check("iroh", "cli_iroh_flags")
def cli_flags(ctx):
    """Entry 25: iroh forward takes --iroh-key/--iroh-relay/--iroh-n0-dns/--iroh-allow-http-relay.

    Boundary: an http relay and a mixed relay list are refused before any dial.
    The no-`iroh`-feature path is cited from source; this box builds the CLI with it.
    """
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    helped = run([autumn(), "iroh", "forward", "--help"])
    flags = ["--iroh-key", "--iroh-relay", "--iroh-n0-dns", "--iroh-allow-http-relay"]
    missing = [f for f in flags if f not in helped.stdout]
    peer = "b" * 64 + "@127.0.0.1:1"
    http_relay = run([autumn(), "iroh", "forward", peer, "--listen", f"127.0.0.1:{free_port()}",
                      "--iroh-relay", "http://x"], timeout=60)
    mixed = run([autumn(), "iroh", "forward", peer, "--listen", f"127.0.0.1:{free_port()}",
                 "--iroh-relay", "n0,https://x.example"], timeout=60)
    ok = (helped.returncode == 0 and not missing and http_relay.returncode == 1
          and "--iroh-relay" in http_relay.stderr + http_relay.stdout and mixed.returncode == 1)
    return ok, (f"missing={missing} http relay exit={http_relay.returncode} "
                f"{(http_relay.stderr or http_relay.stdout).strip()[:160]!r} mixed exit={mixed.returncode} "
                f"no-feature path: {NO_FEATURE_CITE} (source only)")


@check("iroh", "n0_relay_and_dns")
def n0(ctx):
    """Entry 25: --iroh-relay n0 and --iroh-n0-dns reach n0's public relays and DNS."""
    return SKIP, ("n0 relays and DNS are third-party hosts; R14 forbids them in a default drill "
                  "run (doctor's n0 case above checks the config only)")


# --seccomp-bpf stops a traced process only on the traced calls. Without it,
# eight iroh processes under ptrace are too slow on a small CI runner.
STRACE = ["strace", "--seccomp-bpf"]


def _traced(cmd: list[str], log: Path, env: dict[str, str], cwd: Path | None = None):
    """Start `strace ... <program>` in its own process group.

    Stopping strace alone detaches it and leaves the program running, so
    `_stop_group` signals the whole group.
    """
    return subprocess.Popen(cmd, env=env, cwd=cwd, stdout=log.open("w"),
                            stderr=subprocess.STDOUT, start_new_session=True)


def _stop_group(proc: subprocess.Popen, timeout: float = 20) -> None:
    """SIGINT the process group of `proc` (strace and its program), then SIGKILL it."""
    for sig in (signal.SIGINT, signal.SIGKILL):
        try:
            os.killpg(proc.pid, sig)
        except ProcessLookupError:
            break
        try:
            proc.wait(timeout=timeout)
            break
        except subprocess.TimeoutExpired:
            continue
    # strace may exit before its program: wait until the group is empty.
    def gone() -> bool:
        try:
            os.killpg(proc.pid, 0)
        except ProcessLookupError:
            return True
        return False
    if not wait_for("the traced group to exit", gone, timeout, 0.2):
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


LOOPBACK = re.compile(r"^(127\.|::1$|::ffff:127\.|0\.0\.0\.0$|::$)")
ADDR = re.compile(r'sin_addr=inet_addr\("([^"]+)"\)|inet_pton\(AF_INET6, "([^"]+)"')
FD = re.compile(r"<(UDP|TCP)v?6?:\[(.+?)->(.+?)\]>")


def _own_addresses() -> set[str]:
    """This host's own IPv4 addresses, from the kernel's local routes (no `ip` here)."""
    own, prev = set(), ""
    try:
        for line in Path("/proc/net/fib_trie").read_text().splitlines():
            if "/32 host LOCAL" in line:
                own.add(prev.split()[-1])
            prev = line
    except OSError:
        pass
    return own


def _host(endpoint: str) -> str:
    host = endpoint.rsplit(":", 1)[0]
    return host.strip("[]")


def _classify(trace: Path, own: set[str]) -> tuple[int, list[str], list[str]]:
    """Inet sends in an `strace -yy` file: count, sends off this host, UDP connect probes.

    A send to one of this host's own addresses (`own`) stays on this host.
    """
    sends, leaks, probes = 0, [], []

    def outside(dest: str) -> bool:
        return not LOOPBACK.match(dest) and dest not in own

    for line in trace.read_text(errors="replace").splitlines():
        call = re.search(r"\b(connect|sendto|sendmsg|sendmmsg)\(", line)
        if not call or "AF_NETLINK" in line or "AF_UNIX" in line or "UNIX:" in line:
            continue
        dests = [a or b for a, b in ADDR.findall(line)]
        fd = FD.search(line)
        if call.group(1) == "connect":
            away = [d for d in dests if outside(d)]
            if away:
                if fd and fd.group(1) == "TCP":
                    leaks.append(line[:200])
                else:
                    probes.append(away[0])
            continue
        if not dests and fd:
            dests = [_host(fd.group(3))]
        if dests:
            sends += 1
        leaks += [line[:200] for d in dests if outside(d)]
    return sends, leaks, probes


def _traced_basin(work: Path, trace: Path, procs: list) -> bool:
    """Start the confluence under strace in a default environment. Wait
    until six stations flow, then rain once. True when the rain is taken."""
    port = free_port()
    env = clean_env("AUTUMN_", "WATERSHED_")
    # A Unix socket path holds at most 107 bytes. The work directory can be
    # deep (a CI checkout), so the run directory goes in the system temp.
    run_dir = Path(tempfile.mkdtemp(prefix="ws-r14-"))
    atexit.register(shutil.rmtree, run_dir, ignore_errors=True)
    env.update({
        "WATERSHED_RUN_DIR": str(run_dir),
        "WATERSHED_STATION_BIN": str(TARGET / "debug" / "watershed-station"),
        "AUTUMN_SERVER__PORT": str(port),
        "AUTUMN_SERVER__HOST": "127.0.0.1",
    })
    procs.append(_traced([*STRACE, "-f", "-qq", "-yy", "-o", str(trace), "-e",
                          "trace=connect,sendto,sendmsg,sendmmsg",
                          str(TARGET / "debug" / "watershed-confluence")],
                         work / "basin.log", env, cwd=work))
    addr = f"127.0.0.1:{port}"

    def six_flowing() -> bool:
        status, _, body = http("GET", addr, "/api/basin")
        stations = json.loads(body)["stations"] if status == 200 else {}
        return len(stations) == 6 and all(s["state"] == "flowing" for s in stations.values())

    if not wait_for("six flowing stations under strace", six_flowing, 300, 1.0):
        try:
            status, _, body = http("GET", addr, "/api/basin")
            seen = f"{status} {body[:600]!r}"
        except OSError as err:
            seen = f"no answer ({err})"
        log = (work / "basin.log").read_text(errors="replace")[-1500:]
        print(f"      basin not flowing: /api/basin {seen}\n      log tail: {log}")
        # The run directory is removed at exit; keep the station logs.
        if (run_dir / "logs").is_dir():
            shutil.copytree(run_dir / "logs", work / "basin-logs", dirs_exist_ok=True)
        return False
    return http("POST", addr, "/console/rain")[0] == 200


@check("iroh", "r14_no_third_party_host")
def r14(ctx):
    """Entry 25, R14: two stations on iroh, `autumn iroh forward` and a whole
    basin (the confluence and every process it starts) send only on this host.

    Each runs under `strace -f -yy`. A UDP connect() with no data is a
    route probe (netwatch) and is reported, not failed.
    """
    if shutil.which("strace") is None:
        return SKIP, "strace is not installed"
    if autumn() is None:
        return SKIP, "the autumn CLI is not installed"
    built = cargo(["build", "-q", "-p", "watershed-station", "-p", "watershed-confluence"])
    if built.returncode != 0:
        return False, built.stderr[-800:]
    probe = run([*STRACE, "-f", "-qq", "-e", "trace=connect", "true"])
    if probe.returncode != 0:
        return SKIP, f"strace cannot trace here: {probe.stderr.strip()[:200]}"
    work = Path(tempfile.mkdtemp(prefix="iroh-r14-", dir=ctx.work))
    cli_key = work / "keys" / "cli.key"
    keys = {n: work / "keys" / f"{n}.key" for n in ("alpha", "beta")}
    ids = {n: _key_id(k) for n, k in keys.items()}
    cli_id = _key_id(cli_key)
    if None in ids.values() or cli_id is None:
        return False, "autumn iroh id did not make the keys"
    udp = {n: _free_udp() for n in keys}
    dial = {n: f"{ids[n]}@127.0.0.1:{udp[n]}" for n in keys}
    station = str(TARGET / "debug" / "watershed-station")
    procs, traces = [], []
    flowing = False
    try:
        for name, other in (("alpha", "beta"), ("beta", "alpha")):
            trace = work / f"{name}.trace"
            traces.append(trace)
            env = _station_env(keys[name], udp[name], work / f"{name}.sock", {
                "AUTUMN_CLUSTER__ENABLED": "true", "AUTUMN_CLUSTER__SECRET": SECRET,
                "AUTUMN_CLUSTER__TRANSPORT": "iroh", "AUTUMN_CLUSTER__NODE_ID": name,
                "AUTUMN_CLUSTER__SEED_PEERS": dial[other],
                "AUTUMN_CLUSTER__PUSH_INTERVAL_MS": "100",
                # allowed_peers replaces known-peer admission for the cluster too
                # (iroh_transport.rs:247-273), so it lists the other member as well.
                "AUTUMN_IROH__SERVE_APP": "true",
                "AUTUMN_IROH__ALLOWED_PEERS": f"{cli_id},{ids[other]}",
            })
            procs.append(_traced([*STRACE, "-f", "-qq", "-yy", "-o", str(trace), "-e",
                                "trace=connect,sendto,sendmsg,sendmmsg", station],
                               work / f"{name}.log", env, cwd=work))

        def both_see_two():
            for n in keys:
                status, _, body = unix_http(str(work / f"{n}.sock"), "GET", "/basin")
                if status != 200 or len(json.loads(body)["members"]) < 2:
                    return False
            return True

        joined = wait_for("two members", both_see_two, 90, 0.5)
        port = free_port()
        fwd_trace = work / "forward.trace"
        traces.append(fwd_trace)
        procs.append(_traced([*STRACE, "-f", "-qq", "-yy", "-o", str(fwd_trace), "-e",
                            "trace=connect,sendto,sendmsg,sendmmsg", autumn(), "iroh", "forward",
                            dial["alpha"], "--listen", f"127.0.0.1:{port}", "--iroh-key",
                            str(cli_key)], work / "forward.log", clean_env("AUTUMN_")))
        addr = f"127.0.0.1:{port}"
        forwarded = wait_for("forward", lambda: http("GET", addr, "/whoami")[0] == 200, 90, 0.5)
        _, _, who = http("GET", addr, "/whoami")
        basin_trace = work / "basin.trace"
        traces.append(basin_trace)
        flowing = _traced_basin(work, basin_trace, procs)
    finally:
        for p in reversed(procs):
            _stop_group(p)
    own = _own_addresses()
    report = {t.stem: _classify(t, own) for t in traces if t.exists()}
    leaks = {k: v[1] for k, v in report.items() if v[1]}
    counts = {k: v[0] for k, v in report.items()}
    probes = sorted({p for v in report.values() for p in v[2]})
    ok = (joined and forwarded and flowing and cli_id in who.decode() and not leaks
          and all(counts.values()))
    return ok, (f"joined={joined} forwarded={forwarded} basin flowing={flowing} "
                f"inet sends={counts} "
                f"sends off this host={leaks or 'none'} (own addresses {sorted(own)}) "
                f"udp route probes (no data)={probes}")


@check("iroh", "basin_sender_counter_and_members", needs_basin=True)
def basin_metric(ctx):
    """Entry 16 on the live basin: reason="sender" drops stay at 0 and each station counts 8 members."""
    basin = ctx.need_basin()
    plan = basin.plan()
    stations = [n for n, e in plan.items() if e.get("socket") and n not in ("standby", "stranger")
                and n != "operator"]
    seen: dict[str, tuple] = {}

    def sample(text: str, name: str) -> float | None:
        """The value of the series named exactly `name` (labels included)."""
        for line in text.splitlines():
            if line.startswith(name + " "):
                return float(line.rsplit(" ", 1)[1])
        return None

    def all_good() -> bool:
        for n in stations:
            status, _, body = unix_http(plan[n]["socket"], "GET", "/actuator/prometheus")
            text = body.decode(errors="replace")
            seen[n] = (status,
                       sample(text, 'autumn_cluster_frames_rejected_total{reason="sender"}'),
                       sample(text, "autumn_cluster_members"))
        return all(v == (200, 0.0, float(MEMBERS)) for v in seen.values())

    ok = bool(stations) and wait_for("eight members", all_good, 60, 1.0)
    return ok, f"(status, sender drops, members) per station: {seen}"
