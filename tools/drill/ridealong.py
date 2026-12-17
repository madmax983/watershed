"""Operations ride-alongs: changelog entries 10, 26, 38, 55, 61 and 62.

Each check runs a real command: a named test of the `ridealong` test
binary, `autumn doctor`, `openssl`, or the real `gauge-house` binary driven
from here. The zero-route boot is a "Changed" item; it maps to none of the
62 "Added" entries.
"""

from __future__ import annotations

import json
import socket
import ssl
import subprocess
from pathlib import Path

from .core import (SKIP, autumn, cargo_bin, cargo_test, check, clean_env, free_port, http, run,
                   scratch, wait_for)

PKG = "watershed-ridealong"
TEST = "ridealong"


def _require(ctx, module: str, names: list[str], entries: str):
    return cargo_test(ctx, PKG, TEST).require([f"{module}::{n}" for n in names], entries)


class House:
    """One running gauge house binary in its own work directory."""

    def __init__(self, work: Path, toml: str = "", env: dict | None = None):
        self.binary = cargo_bin(PKG, "gauge-house")
        self.work = work
        work.mkdir(parents=True, exist_ok=True)
        (work / "autumn.toml").write_text(toml)
        self.port = free_port()
        self.addr = f"127.0.0.1:{self.port}"
        self.log = work / "house.log"
        full = clean_env({"AUTUMN_SERVER__PORT": str(self.port), "AUTUMN_SERVER__HOST": "127.0.0.1"})
        full.update(env or {})
        self.proc = subprocess.Popen([str(self.binary)], env=full, cwd=work,
                                     stdout=self.log.open("w"), stderr=subprocess.STDOUT)

    def wait_listening(self) -> bool:
        def up():
            if self.proc.poll() is not None:
                return True
            with socket.create_connection(("127.0.0.1", self.port), timeout=1):
                return True
        return wait_for("the gauge house", up, 60) and self.proc.poll() is None

    def wait_exit(self) -> int | None:
        wait_for("the gauge house to exit", lambda: self.proc.poll() is not None, 60)
        return self.proc.poll()

    def stop(self) -> None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()


def make_certs(work: Path) -> None:
    """A test CA and a server certificate for localhost and 127.0.0.1."""
    work.mkdir(parents=True, exist_ok=True)
    ec = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1"]
    steps = [
        ["openssl", "req", "-x509", "-nodes", "-days", "2", *ec, "-keyout", "ca.key", "-out", "ca.pem",
         "-subj", "/CN=Watershed drill CA", "-addext", "basicConstraints=critical,CA:TRUE",
         "-addext", "keyUsage=critical,keyCertSign,cRLSign"],
        ["openssl", "req", "-nodes", *ec, "-keyout", "server.key", "-out", "server.csr",
         "-subj", "/CN=localhost"],
    ]
    for cmd in steps:
        out = run(cmd, cwd=work)
        if out.returncode != 0:
            raise RuntimeError(f"{cmd}: {out.stderr}")
    (work / "server.ext").write_text(
        "subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\n"
        "keyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n")
    out = run(["openssl", "x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
               "-CAcreateserial", "-days", "2", "-extfile", "server.ext", "-out", "server.pem"], cwd=work)
    if out.returncode != 0:
        raise RuntimeError(out.stderr)


def tls_toml(work: Path, extra: str = "") -> str:
    return (f'[server.tls]\ncert_path = "{work}/server.pem"\nkey_path = "{work}/server.key"\n'
            f"{extra}\n")


def has_ml_kem(version: tuple = ssl.OPENSSL_VERSION_INFO) -> bool:
    """True when an OpenSSL of this `version` offers X25519MLKEM768 (3.5 and later)."""
    return tuple(version[:2]) >= (3, 5)


def python_tls(work: Path, port: int) -> tuple[bool, str]:
    """A handshake with Python's `ssl`. On OpenSSL 3.5 or later it offers
    X25519MLKEM768 first, so it is a hybrid post-quantum client."""
    context = ssl.create_default_context(cafile=str(work / "ca.pem"))
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=10) as raw:
            with context.wrap_socket(raw, server_hostname="localhost") as tls:
                return True, f"{tls.version()} via {ssl.OPENSSL_VERSION}"
    except (ssl.SSLError, OSError) as err:
        return False, f"{err} via {ssl.OPENSSL_VERSION}"


PQ_WANT = {"classical -> post_quantum_only": False, "classical -> hybrid": True,
           "ML-KEM -> post_quantum_only": True}
ML_KEM_LEG = "ML-KEM -> post_quantum_only"


def pq_verdict(results: dict[str, tuple[bool, str]]) -> tuple:
    """Judge the handshakes. With no ML-KEM leg the check skips; it never passes."""
    detail = "entry 55: " + "; ".join(
        f"{k}: {'accepted' if ok else 'refused'} ({why})" for k, (ok, why) in results.items())
    wrong = [k for k, (ok, _) in results.items() if ok != PQ_WANT[k]]
    if wrong:
        return False, f"{detail}; wrong: {wrong}"
    if ML_KEM_LEG not in results:
        return SKIP, (f"{detail}; no ML-KEM client: Python's {ssl.OPENSSL_VERSION} is before "
                      "OpenSSL 3.5. ridealong.pq_tls_tests covers the hybrid client in Rust")
    return True, detail


def openssl_classical(work: Path, port: int) -> tuple[bool, str]:
    """A handshake with the `openssl` CLI (3.0, no ML-KEM) and only the
    classical groups X25519 and P-256."""
    out = run(["openssl", "s_client", "-connect", f"127.0.0.1:{port}", "-servername", "localhost",
               "-CAfile", str(work / "ca.pem"), "-verify_return_error", "-groups", "X25519:P-256",
               "-brief"], input_text="", timeout=30)
    version = run(["openssl", "version"]).stdout.strip()
    lines = [l for l in (out.stdout + out.stderr).splitlines() if l.strip()]
    return out.returncode == 0, f"exit {out.returncode}, {lines[-1] if lines else ''} ({version})"


def doctor(work: Path) -> tuple[int, dict]:
    out = run([autumn(), "doctor", "--json"], cwd=work, env={"NO_COLOR": "1"}, timeout=300)
    try:
        checks = {c["name"]: c for c in json.loads(out.stdout)["checks"]}
    except (ValueError, KeyError):
        checks = {"_raw": {"status": "unparsed", "detail": (out.stdout + out.stderr)[-1500:]}}
    return out.returncode, checks


# ── entry 38: devtools ──────────────────────────────────────────────────

@check("ridealong", "devtools_tests")
def devtools_tests(ctx):
    return _require(ctx, "devtools", [
        "a_dev_process_answers_hello_and_advertises_the_protocol",
        "the_request_buffer_records_the_reading",
        "the_guard_refuses_a_foreign_host_a_missing_mark_and_a_foreign_origin",
        "local_hosts_and_extension_origins_pass_the_guard",
        "the_allow_lists_widen_and_narrow_the_guard",
        "with_devtools_off_there_is_no_route_and_no_header",
        "a_prod_profile_has_no_devtools_routes",
    ], "entry 38")


@check("ridealong", "devtools_real_guard")
def devtools_real_guard(ctx):
    house = House(scratch() / "devtools", env={"AUTUMN_DEV__DEVTOOLS": "true"})
    try:
        if not house.wait_listening():
            return False, house.log.read_text()[-2000:]
        _, headers, _ = http("GET", house.addr, "/reading")
        discovery = headers.get("x-autumn-devtools", "")
        mark = {"x-autumn-devtools": "1"}
        ok_status, _, ok_body = http("GET", house.addr, "/_autumn/devtools/hello",
                                     headers={**mark, "Host": "localhost"})
        bad_status, bad_headers, bad_body = http("GET", house.addr, "/_autumn/devtools/hello",
                                                 headers={**mark, "Host": "evil.example"})
        cors = [k for k in bad_headers if k.startswith("access-control-")]
        protocol = json.loads(ok_body).get("protocol") if ok_status == 200 else None
        problem = json.loads(bad_body).get("type") if bad_status == 403 else None
        detail = (f"entry 38: discovery {discovery!r}; hello on localhost {ok_status} {protocol}; "
                  f"Host evil.example {bad_status} {problem}; CORS headers on the refusal {cors}")
        passed = (discovery.startswith("v=1;") and ok_status == 200
                  and protocol == "autumn-devtools/1" and bad_status == 403
                  and problem == "https://autumn.dev/problems/devtools/forbidden" and not cors)
        return passed, detail
    finally:
        house.stop()


# ── entry 10: Ledger EQP ────────────────────────────────────────────────

@check("ridealong", "ledger_eqp_gate")
def ledger_eqp_gate(ctx):
    return _require(ctx, "ledger_eqp", [
        "every_statement_of_the_gauge_ledger_passes_the_gate",
        "a_seeded_query_on_an_unindexed_column_fails_with_a_full_scan",
        "a_seeded_sort_on_an_unindexed_column_fails_with_a_temp_b_tree",
        "the_gate_names_each_bad_statement",
        "a_covering_index_scan_is_still_a_full_scan",
        "an_automatic_index_is_a_finding",
        "a_statement_on_a_missing_table_is_an_error_not_a_pass",
        "a_question_mark_in_quotes_is_not_a_parameter",
    ], "entry 10 (Watershed's own EQP gate)")


@check("ridealong", "ledger_capture_plan_record")
def ledger_capture_plan_record(ctx):
    return SKIP, ("entry 10, optional part: not run. autumn-web ledger_capture.rs:62 sets "
                  "WORKSPACE_ROOT to CARGO_MANIFEST_DIR/../.. (the registry), and record() "
                  "returns at :350 when resolve_site (:406) finds no frame under it. An app "
                  "statement has no such frame, so the capture writes no plan record for it. "
                  "The feature also pulls in postgres. The EQP gate above covers the claim.")


# ── entry 26: HTTP/3 ────────────────────────────────────────────────────

@check("ridealong", "http3_tests")
def http3_tests(ctx):
    return _require(ctx, "http3", [
        "tcp_responses_advertise_h3_on_the_same_port",
        "the_process_answers_over_h3",
        "without_http3_there_is_no_alt_svc",
        "http3_without_tls_does_not_boot",
    ], "entry 26")


@check("ridealong", "doctor_http3")
def doctor_http3(ctx):
    if autumn() is None:
        return SKIP, "the autumn CLI is not on PATH"
    base = scratch()
    plain = base / "no-tls"
    plain.mkdir()
    (plain / "autumn.toml").write_text("[server.http3]\nenabled = true\n")
    code_a, a = doctor(plain)
    tls = base / "tls"
    make_certs(tls)
    (tls / "autumn.toml").write_text(tls_toml(tls, "[server.http3]\nenabled = true\n"))
    code_b, b = doctor(tls)
    ha, hb = a.get("http3", {}), b.get("http3", {})
    detail = (f"entry 26: without TLS exit {code_a} http3={ha.get('status')} ({ha.get('detail')}); "
              f"with TLS exit {code_b} http3={hb.get('status')} ({hb.get('detail')})")
    passed = (code_a == 1 and ha.get("status") == "fail" and code_b == 0
              and hb.get("status") in ("pass", "warn"))
    return passed, detail


# ── entry 55: post-quantum-only TLS ─────────────────────────────────────

@check("ridealong", "pq_tls_tests")
def pq_tls_tests(ctx):
    return _require(ctx, "pq_tls", [
        "a_post_quantum_only_listener_takes_a_hybrid_client",
        "a_post_quantum_only_listener_refuses_a_classical_client",
        "the_quic_listener_has_the_same_rule",
        "the_default_hybrid_listener_keeps_classical_clients",
        "an_unknown_key_exchange_in_toml_stops_the_boot",
        "the_env_override_sets_post_quantum_only",
    ], "entry 55")


@check("ridealong", "pq_tls_external_clients")
def pq_tls_external_clients(ctx):
    """Two clients outside Rust: `openssl s_client` (classical groups only) and
    Python `ssl` on OpenSSL 3.5 or later (hybrid ML-KEM). With an older
    OpenSSL, Python has no ML-KEM, so the check skips."""
    work = scratch() / "pq"
    make_certs(work)
    strict = House(work / "strict", tls_toml(work, 'key_exchange = "post_quantum_only"'))
    hybrid = House(work / "hybrid", tls_toml(work))
    try:
        if not (strict.wait_listening() and hybrid.wait_listening()):
            return False, strict.log.read_text()[-1500:] + hybrid.log.read_text()[-1500:]
        results = {
            "classical -> post_quantum_only": openssl_classical(work, strict.port),
            "classical -> hybrid": openssl_classical(work, hybrid.port),
        }
        if has_ml_kem():
            results[ML_KEM_LEG] = python_tls(work, strict.port)
        return pq_verdict(results)
    finally:
        strict.stop()
        hybrid.stop()


@check("ridealong", "finding_env_key_exchange_fails_open")
def finding_env_key_exchange_fails_open(ctx):
    """Pinned finding: a misspelt env value is ignored, and the listener stays hybrid."""
    return _require(ctx, "pq_tls", ["a_misspelt_env_override_fails_open_to_hybrid"],
                    "entry 55 finding (env_overrides.rs:161-167 ignores a bad value)")


@check("ridealong", "finding_doctor_passes_bad_key_exchange")
def finding_doctor_passes_bad_key_exchange(ctx):
    """Pinned finding: doctor checks key names, not values."""
    if autumn() is None:
        return SKIP, "the autumn CLI is not on PATH"
    work = scratch() / "bad-kx"
    make_certs(work)
    toml = tls_toml(work, 'key_exchange = "classical"')
    (work / "autumn.toml").write_text(toml)
    code, checks = doctor(work)
    house = House(work / "boot", toml)
    try:
        exit_code = house.wait_exit()
        log = house.log.read_text()
    finally:
        house.stop()
    toml_check = checks.get("autumn_toml", {})
    detail = (f"entry 55 finding: doctor exit {code}, autumn_toml={toml_check.get('status')} "
              f"({toml_check.get('detail')}); the app exits {exit_code}: "
              f"{log.strip().splitlines()[0] if log.strip() else '(no log)'}")
    return toml_check.get("status") == "pass" and exit_code not in (None, 0), detail


# ── entry 61: SNS skip ──────────────────────────────────────────────────

@check("ridealong", "sns_skip")
def sns_skip(ctx):
    return _require(ctx, "sns_skip", ["the_skip_applies_to_its_own_router_only"], "entry 61")


# ── entry 62: TenantId ──────────────────────────────────────────────────

@check("ridealong", "tenant_id")
def tenant_id(ctx):
    return _require(ctx, "tenant_id", [
        "a_reading_is_stamped_with_the_typed_tenant_and_hidden_from_others",
        "the_current_tenant_id_is_typed_inside_the_scope_only",
        "a_save_outside_any_tenant_scope_is_refused",
    ], "entry 62")


# ── "Changed": zero .routes() ───────────────────────────────────────────

@check("ridealong", "zero_routes")
def zero_routes(ctx):
    ran = _require(ctx, "zero_routes", [
        "an_app_with_only_a_merged_router_boots_and_serves",
        "a_path_outside_the_merged_router_is_404",
    ], "Changed item (not in the 62 Added entries)")
    if not ran[0]:
        return ran
    house = House(scratch() / "zero")
    try:
        if not house.wait_listening():
            return False, house.log.read_text()[-2000:]
        health = http("GET", house.addr, "/health")[0]
        status, _, body = http("GET", house.addr, "/reading")
        detail = f"{ran[1]}; real process: /health {health}, /reading {status} {body[:40]!r}"
        return health == 200 and status == 200 and b"142" in body, detail
    finally:
        house.stop()
