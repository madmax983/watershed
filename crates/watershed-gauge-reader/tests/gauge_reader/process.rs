//! I-8 against the real `watershed-gauge-reader` binary (R10).
//!
//! The tests start the process and speak MCP over HTTP. Nothing is mocked.
//! The expiry case is in `tests/calibrate.rs`: a real process reads the
//! system clock, and `AppBuilder` has no clock hook, so a real expiry
//! needs a 15-minute wait.

use crate::common::{GaugeReader, Reply, tamper};
use serde_json::{Value, json};

const MODERN: &str = "2026-07-28";

fn call(r: &GaugeReader, caller: &str, tool: &str, arguments: &Value, extra: &Value) -> Value {
    let mut params = json!({
        "name": tool,
        "arguments": arguments,
        "_meta": {
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientInfo": { "name": "drill", "version": "1.0.0" },
            "io.modelcontextprotocol/clientCapabilities": { "elicitation": { "url": {}, "form": {} } },
        },
    });
    if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
        params.extend(extra.clone());
    }
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    let reply = r.request(
        "POST",
        "/mcp",
        &[
            ("accept", "application/json, text/event-stream"),
            ("authorization", caller),
            ("mcp-protocol-version", MODERN),
            ("mcp-method", "tools/call"),
            ("mcp-name", tool),
        ],
        Some(&body.to_string()),
    );
    assert_eq!(reply.status, 200, "{reply:?}");
    reply.json()
}

fn args(station: &str, observed_cm: u32) -> Value {
    json!({ "station": station, "body": { "observed_cm": observed_cm } })
}

fn retry_extra(state: &Value) -> Value {
    json!({
        "inputResponses": {
            "offset": { "action": "accept", "content": { "offset_cm": 15 } },
            "sign_off": { "action": "accept" },
        },
        "requestState": state,
    })
}

/// Round 1, then the sign-off through the page the URL names.
fn paused(r: &GaugeReader) -> Value {
    let first = call(
        r,
        "Bearer ada",
        "calibrate_gauge",
        &args("upper-ford", 200),
        &json!({}),
    );
    assert_eq!(first["result"]["resultType"], "input_required", "{first}");
    let url = first["result"]["inputRequests"]["sign_off"]["params"]["url"]
        .as_str()
        .expect("sign-off url");
    let path = url
        .strip_prefix(&format!("http://{}", r.addr))
        .expect("the URL points at this process");
    let signed: Reply = r.request("POST", path, &[], None);
    assert_eq!(signed.status, 200, "{signed:?}");
    first["result"]["requestState"].clone()
}

fn assert_refused(out: &Value, why: &str) {
    assert_eq!(out["error"]["code"], -32602, "{out}");
    let message = out["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains(why), "expected {why:?}: {out}");
}

#[test]
fn a_real_process_pauses_resumes_and_refuses_every_replay() {
    let r = GaugeReader::start();
    let state = paused(&r);

    // Refused: another caller, another tool, other arguments, a broken seal.
    let other_caller = call(
        &r,
        "Bearer mallory",
        "calibrate_gauge",
        &args("upper-ford", 200),
        &retry_extra(&state),
    );
    assert_refused(&other_caller, "belongs to another call");
    let other_tool = call(
        &r,
        "Bearer ada",
        "read_gauge",
        &json!({ "station": "upper-ford" }),
        &retry_extra(&state),
    );
    assert_refused(&other_tool, "belongs to another call");
    let other_args = call(
        &r,
        "Bearer ada",
        "calibrate_gauge",
        &args("upper-ford", 201),
        &retry_extra(&state),
    );
    assert_refused(&other_args, "belongs to another call");
    let token = tamper(state.as_str().expect("token"));
    let tampered = call(
        &r,
        "Bearer ada",
        "calibrate_gauge",
        &args("upper-ford", 200),
        &retry_extra(&json!(token)),
    );
    assert_refused(&tampered, "the seal does not open");

    // The refusals did not spend the state: the right retry completes.
    let done = call(
        &r,
        "Bearer ada",
        "calibrate_gauge",
        &args("upper-ford", 200),
        &retry_extra(&state),
    );
    assert_eq!(done["result"]["resultType"], "complete", "{done}");
    let text = done["result"]["content"][0]["text"].as_str().expect("text");
    let calibration: Value = serde_json::from_str(text).expect("json");
    assert_eq!(calibration["corrected_cm"], 215);
}

#[test]
fn a_state_from_another_process_does_not_open() {
    let a = GaugeReader::start();
    let b = GaugeReader::start();
    let state = paused(&a);
    let out = call(
        &b,
        "Bearer ada",
        "calibrate_gauge",
        &args("upper-ford", 200),
        &retry_extra(&state),
    );
    assert_refused(&out, "the seal does not open");
}

#[test]
fn a_direct_http_call_to_the_real_route_gets_428() {
    let r = GaugeReader::start();
    let reply = r.request(
        "POST",
        "/api/stations/upper-ford/calibrate",
        &[],
        Some(r#"{"observed_cm": 200}"#),
    );
    assert_eq!(reply.status, 428, "{reply:?}");
    let out = reply.json();
    assert_eq!(out["error"], "input_required", "{out}");
    assert!(out.get("requestState").is_none(), "{out}");
}
