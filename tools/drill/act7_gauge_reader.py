"""Act 7, the gauge reader: a tool that asks first (R10, I-8, entry 8).

Each check runs a real command: a named `cargo test` target of
`watershed-gauge-reader`, or the real binary driven over HTTP from here.
"""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

from .core import cargo_bin, cargo_test, check, clean_env, free_port, http, scratch, wait_for

PKG = "watershed-gauge-reader"
TEST = "gauge_reader"
MODERN = "2026-07-28"


@check("act7", "desk_rules")
def desk_rules(ctx):
    """Supporting: offsets, tickets, one-use sign-off."""
    return cargo_test(ctx, PKG, TEST).require([
        "desk::the_offset_range_ends_at_plus_and_minus_500",
        "desk::a_calibration_completes_only_after_the_sign_off",
        "desk::a_ticket_is_used_once",
        "desk::a_ticket_belongs_to_one_station",
        "desk::the_desk_keeps_at_most_max_open_tickets_and_drops_the_oldest",
    ], "Act 7 desk")


@check("act7", "round_one_input_required")
def round_one(ctx):
    return cargo_test(ctx, PKG, TEST).require([
        "calibrate::round_one_asks_for_the_offset_and_the_sign_off",
        "calibrate::a_form_only_client_gets_a_tool_error_with_the_sign_off_link",
    ], "entry 8, R10")


@check("act7", "retry_completes")
def retry_completes(ctx):
    return cargo_test(ctx, PKG, TEST).require([
        "calibrate::the_retry_completes_after_the_sign_off",
        "calibrate::the_offset_range_ends_at_500",
        "calibrate::a_retry_before_the_sign_off_asks_again_for_the_sign_off_only",
        "calibrate::a_declined_offset_cancels_the_calibration",
        "calibrate::the_same_arguments_in_another_key_order_are_the_same_call",
    ], "entry 8, R10")


@check("act7", "replay_refused")
def replay_refused(ctx):
    return cargo_test(ctx, PKG, TEST).require([
        "calibrate::a_replay_by_another_caller_is_refused",
        "calibrate::a_replay_into_another_tool_is_refused",
        "calibrate::a_replay_with_other_arguments_is_refused",
        "calibrate::a_replay_after_the_expiry_is_refused",
        "calibrate::a_replay_at_the_last_second_of_the_ttl_completes",
        "calibrate::a_tampered_state_is_refused",
        "calibrate::a_state_that_is_not_a_seal_is_refused",
    ], "entry 8, I-8 (caller, tool, arguments, expiry, tamper)")


@check("act7", "regressions")
def regressions(ctx):
    return cargo_test(ctx, PKG, TEST).require([
        "calibrate::answers_without_a_sealed_state_start_round_one_again",
        "calibrate::a_completed_state_cannot_complete_again",
    ], "I-8 regressions")


@check("act7", "direct_http_428")
def direct_428(ctx):
    return cargo_test(ctx, PKG, TEST).require([
        "calibrate::a_direct_http_call_gets_428_and_no_state",
    ], "entry 8")


@check("act7", "real_process_tests")
def real_process_tests(ctx):
    return cargo_test(ctx, PKG, TEST).require([
        "process::a_real_process_pauses_resumes_and_refuses_every_replay",
        "process::a_state_from_another_process_does_not_open",
        "process::a_direct_http_call_to_the_real_route_gets_428",
    ], "entry 8, I-8 against the real binary")


class Reader:
    """One running gauge reader binary."""

    def __init__(self, binary: Path, work: Path):
        self.port = free_port()
        self.addr = f"127.0.0.1:{self.port}"
        work.mkdir(parents=True, exist_ok=True)
        self.log = work / "gauge-reader.log"
        env = clean_env({
            "AUTUMN_SERVER__PORT": str(self.port),
            "AUTUMN_SERVER__HOST": "127.0.0.1",
            "WATERSHED_GAUGE_PUBLIC_URL": f"http://{self.addr}",
        })
        self.proc = subprocess.Popen([str(binary)], env=env, cwd=work,
                                     stdout=self.log.open("w"), stderr=subprocess.STDOUT)
        if not wait_for("the gauge reader", lambda: http("GET", self.addr, "/health")[0] == 200, 60):
            self.stop()
            raise RuntimeError(f"the gauge reader did not start; see {self.log}")

    def call(self, caller: str, tool: str, arguments: dict, extra: dict | None = None) -> dict:
        params = {
            "name": tool,
            "arguments": arguments,
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientInfo": {"name": "drill", "version": "1"},
                "io.modelcontextprotocol/clientCapabilities": {"elicitation": {"url": {}, "form": {}}},
            },
        }
        params.update(extra or {})
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params})
        status, _, data = http("POST", self.addr, "/mcp", body, headers={
            "accept": "application/json, text/event-stream",
            "authorization": caller,
            "mcp-protocol-version": MODERN,
            "mcp-method": "tools/call",
            "mcp-name": tool,
        })
        if status != 200:
            raise RuntimeError(f"/mcp answered {status}: {data[:500]!r}")
        return json.loads(data)

    def stop(self) -> None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()


def _args(observed: int) -> dict:
    return {"station": "upper-ford", "body": {"observed_cm": observed}}


def _answers(state) -> dict:
    return {
        "inputResponses": {
            "offset": {"action": "accept", "content": {"offset_cm": -9}},
            "sign_off": {"action": "accept"},
        },
        "requestState": state,
    }


def _refused(out: dict, why: str) -> bool:
    err = out.get("error") or {}
    return err.get("code") == -32602 and why in err.get("message", "")


@check("act7", "drill_real_process")
def drill_real_process(ctx):
    """R10 and I-8 from outside: the drill is the MCP client."""
    binary = cargo_bin(PKG, PKG)
    work = scratch()
    a = Reader(binary, work / "a")
    b = Reader(binary, work / "b")
    steps = []
    try:
        first = a.call("Bearer ada", "calibrate_gauge", _args(200))
        result = first.get("result", {})
        if result.get("resultType") != "input_required":
            return False, f"round 1 did not pause: {first}"
        modes = {k: v["params"]["mode"] for k, v in result["inputRequests"].items()}
        steps.append(f"round 1: input_required {modes}")
        state = result["requestState"]
        url = result["inputRequests"]["sign_off"]["params"]["url"]
        path = url.removeprefix(f"http://{a.addr}")
        status, _, _ = http("POST", a.addr, path)
        steps.append(f"sign-off POST {path[:20]}...: {status}")
        if status != 200:
            return False, "\n".join(steps)
        mid = len(state) // 2
        token = state[:mid] + ("B" if state[mid] == "A" else "A") + state[mid + 1:]
        refusals = {
            "another caller": (a.call("Bearer mallory", "calibrate_gauge", _args(200), _answers(state)),
                               "belongs to another call"),
            "another tool": (a.call("Bearer ada", "read_gauge", {"station": "upper-ford"}, _answers(state)),
                             "belongs to another call"),
            "other arguments": (a.call("Bearer ada", "calibrate_gauge", _args(201), _answers(state)),
                                "belongs to another call"),
            "a tampered seal": (a.call("Bearer ada", "calibrate_gauge", _args(200), _answers(token)),
                                "the seal does not open"),
            "another process": (b.call("Bearer ada", "calibrate_gauge", _args(200), _answers(state)),
                                "the seal does not open"),
        }
        for label, (out, why) in refusals.items():
            ok = _refused(out, why)
            steps.append(f"replay with {label}: {'refused -32602' if ok else out}")
            if not ok:
                return False, "\n".join(steps)
        done = a.call("Bearer ada", "calibrate_gauge", _args(200), _answers(state))
        text = done.get("result", {}).get("content", [{}])[0].get("text", "{}")
        calibration = json.loads(text)
        steps.append(f"retry: {done.get('result', {}).get('resultType')} {calibration}")
        if calibration.get("corrected_cm") != 191:
            return False, "\n".join(steps)
        status, _, body = http("POST", a.addr, "/api/stations/upper-ford/calibrate",
                               json.dumps({"observed_cm": 200}))
        steps.append(f"direct HTTP: {status} {body[:60]!r}")
        if status != 428 or b"requestState" in body:
            return False, "\n".join(steps)
        steps.append("expiry: covered by calibrate.rs with a TickingClock; AppBuilder has no clock hook")
        return True, "entry 8, R10, I-8\n" + "\n".join(steps)
    finally:
        a.stop()
        b.stop()
