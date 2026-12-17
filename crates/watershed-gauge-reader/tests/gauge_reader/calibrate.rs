//! `calibrate_gauge` over MCP under `TestApp`: the pause, the retry and
//! every refused replay (R10, I-8). The real-process twin is
//! `tests/process.rs`.

use std::time::Duration;

use autumn_web::test::{TestApp, TestClient, TestResponse};
use autumn_web::time::{TickingClock, Timestamp};
use serde_json::{Value, json};
use watershed_gauge_reader::desk::{MAX_OPEN_TICKETS_PER_CALLER, SignOffTicket};
use watershed_gauge_reader::settings::Settings;

use crate::common::{ADA, ADA_TOKEN, CALLERS, HYDROLOGISTS, MALLORY, grace_form, tamper};

const MODERN: &str = "2026-07-28";
const PUBLIC_URL: &str = "http://gauge.test";

struct Reader {
    client: TestClient,
    clock: TickingClock,
}

fn reader() -> Reader {
    let start: Timestamp = "2026-12-16T09:00:00Z".parse().expect("timestamp");
    let clock = TickingClock::starting_at(start);
    let client = TestApp::new()
        .routes(watershed_gauge_reader::routes())
        .mount_mcp(watershed_gauge_reader::MCP_PATH)
        .with_clock(clock.clone())
        .state_initializer(watershed_gauge_reader::install(&settings()))
        .build();
    Reader { client, clock }
}

fn settings() -> Settings {
    Settings::new(PUBLIC_URL)
        .and_then(|s| s.with_callers(CALLERS))
        .and_then(|s| s.with_hydrologists(HYDROLOGISTS))
        .expect("settings")
}

/// Both elicitation modes, as a full MCP client declares them.
fn both_modes() -> Value {
    json!({ "elicitation": { "url": {}, "form": {} } })
}

fn calibrate_args(station: &str, observed_cm: u32) -> Value {
    json!({ "station": station, "body": { "observed_cm": observed_cm } })
}

async fn call(
    client: &TestClient,
    caller: &str,
    tool: &str,
    arguments: Value,
    extra: Value,
    capabilities: &Value,
) -> Value {
    let mut params = json!({
        "name": tool,
        "arguments": arguments,
        "_meta": {
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientInfo": { "name": "gauge-test", "version": "1.0.0" },
            "io.modelcontextprotocol/clientCapabilities": capabilities,
        },
    });
    if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
        params.extend(extra.clone());
    }
    let resp: TestResponse = client
        .post(watershed_gauge_reader::MCP_PATH)
        .header("accept", "application/json, text/event-stream")
        .header("authorization", caller)
        .header("mcp-protocol-version", MODERN)
        .header("mcp-method", "tools/call")
        .header("mcp-name", tool)
        .json(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": params}))
        .send()
        .await;
    resp.assert_ok();
    resp.json::<Value>()
}

/// Round 1 as the hydrologist Ada.
async fn first_round(r: &Reader) -> Value {
    call(
        &r.client,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        json!({}),
        &both_modes(),
    )
    .await
}

fn state_of(round: &Value) -> Value {
    round["result"]["requestState"].clone()
}

fn ticket_of(round: &Value) -> SignOffTicket {
    let url = round["result"]["inputRequests"]["sign_off"]["params"]["url"]
        .as_str()
        .expect("sign-off url");
    let tail = url
        .strip_prefix(&format!("{PUBLIC_URL}/sign-off/"))
        .expect("url on the desk");
    SignOffTicket::parse(tail).expect("ticket")
}

/// Grace signs off with her desk key.
async fn sign_off(r: &Reader, ticket: &SignOffTicket) {
    r.client
        .post(&format!("/sign-off/{}", ticket.as_str()))
        .form(&grace_form())
        .send()
        .await
        .assert_status(200);
}

fn answers(offset_cm: i64) -> Value {
    json!({
        "offset": { "action": "accept", "content": { "offset_cm": offset_cm } },
        "sign_off": { "action": "accept" },
    })
}

async fn retry(
    r: &Reader,
    caller: &str,
    tool: &str,
    arguments: Value,
    state: Value,
    offset_cm: i64,
) -> Value {
    call(
        &r.client,
        caller,
        tool,
        arguments,
        json!({ "inputResponses": answers(offset_cm), "requestState": state }),
        &both_modes(),
    )
    .await
}

fn completed(out: &Value) -> Value {
    let result = &out["result"];
    assert_eq!(result["resultType"], "complete", "{out}");
    assert_eq!(result["isError"], false, "{out}");
    let text = result["content"][0]["text"].as_str().expect("text");
    serde_json::from_str(text).expect("tool JSON")
}

fn assert_refused(out: &Value, why: &str) {
    assert_eq!(out["error"]["code"], -32602, "{out}");
    let message = out["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("requestState"), "{out}");
    assert!(message.contains(why), "expected {why:?}: {out}");
}

// ── round 1 ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn round_one_asks_for_the_offset_and_round_two_for_the_sign_off() {
    let r = reader();
    let out = first_round(&r).await;
    let result = &out["result"];
    assert_eq!(result["resultType"], "input_required", "{out}");
    let offset = &result["inputRequests"]["offset"]["params"];
    assert_eq!(offset["mode"], "form", "{out}");
    assert_eq!(
        offset["requestedSchema"]["properties"]["offset_cm"]["type"],
        "integer"
    );
    assert_eq!(offset["requestedSchema"]["required"][0], "offset_cm");
    assert!(
        result["inputRequests"].get("sign_off").is_none(),
        "no sign-off URL before the desk holds the offset: {out}"
    );
    let state = state_of(&out);
    let token = state.as_str().expect("requestState");
    assert!(
        !token.contains("upper-ford"),
        "the state is sealed: {token}"
    );

    let second = retry(
        &r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state,
        -7,
    )
    .await;
    let result = &second["result"];
    assert_eq!(result["resultType"], "input_required", "{second}");
    assert!(result["inputRequests"].get("offset").is_none(), "{second}");
    let sign_off = &result["inputRequests"]["sign_off"]["params"];
    assert_eq!(sign_off["mode"], "url", "{second}");
    let _ = ticket_of(&second);
}

#[tokio::test]
async fn a_form_only_client_gets_a_tool_error_with_the_sign_off_link() {
    let r = reader();
    let out = call(
        &r.client,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        json!({}),
        &json!({ "elicitation": {} }),
    )
    .await;
    let result = &out["result"];
    assert_eq!(result["isError"], true, "{out}");
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains(&format!("{PUBLIC_URL}/sign-off")), "{text}");
    assert!(
        !text.contains(&format!("{PUBLIC_URL}/sign-off/")),
        "a call that cannot finish gets no ticket: {text}"
    );
    assert!(result.get("requestState").is_none(), "{out}");
    r.client
        .get("/sign-off")
        .send()
        .await
        .assert_body_contains("URL elicitation");
}

#[tokio::test]
async fn a_direct_http_call_gets_428_and_no_state() {
    let r = reader();
    let resp = r
        .client
        .post("/api/stations/upper-ford/calibrate")
        .header("authorization", ADA)
        .json(&json!({ "observed_cm": 120 }))
        .send()
        .await;
    assert_eq!(resp.status.as_u16(), 428);
    let out = resp.json::<Value>();
    assert_eq!(out["error"], "input_required", "{out}");
    assert_eq!(out["inputRequests"]["offset"]["params"]["mode"], "form");
    assert!(out.get("requestState").is_none(), "{out}");
    let url = out["inputRequests"]["sign_off"]["params"]["url"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(url, format!("{PUBLIC_URL}/sign-off"), "no ticket: {out}");
}

#[tokio::test]
async fn a_bad_station_slug_is_a_tool_error() {
    let r = reader();
    let out = call(
        &r.client,
        ADA,
        "calibrate_gauge",
        calibrate_args("Upper Ford", 120),
        json!({}),
        &both_modes(),
    )
    .await;
    assert_eq!(out["result"]["isError"], true, "{out}");
}

// ── the retry ───────────────────────────────────────────────────────────

#[tokio::test]
async fn the_retry_completes_after_the_sign_off() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state_of(&first),
        -7,
    )
    .await;
    let calibration = completed(&out);
    assert_eq!(calibration["station"], "upper-ford");
    assert_eq!(
        calibration["signed_off_by"], "grace",
        "the desk records who"
    );
    assert_eq!(calibration["observed_cm"], 120);
    assert_eq!(calibration["offset_cm"], -7);
    assert_eq!(calibration["corrected_cm"], 113);

    let read = call(
        &r.client,
        ADA,
        "read_gauge",
        json!({ "station": "upper-ford" }),
        json!({}),
        &both_modes(),
    )
    .await;
    assert_eq!(completed(&read)["corrected_cm"], 113, "{read}");
}

#[tokio::test]
async fn the_offset_range_ends_at_500() {
    let r = reader();
    let first = first_round(&r).await;
    let args = calibrate_args("upper-ford", 120);
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        args.clone(),
        state_of(&first),
        501,
    )
    .await;
    assert_eq!(out["result"]["resultType"], "input_required", "{out}");
    let message = out["result"]["inputRequests"]["offset"]["params"]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains("501"), "{out}");
    assert!(
        out["result"]["inputRequests"].get("sign_off").is_none(),
        "no sign-off before a valid offset: {out}"
    );
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        args.clone(),
        state_of(&out),
        500,
    )
    .await;
    sign_off(&r, &ticket_of(&out)).await;
    let out = retry(&r, ADA, "calibrate_gauge", args, state_of(&out), 500).await;
    assert_eq!(completed(&out)["corrected_cm"], 620);
}

#[tokio::test]
async fn a_retry_before_the_sign_off_asks_again_for_the_sign_off_only() {
    let r = reader();
    let (_, out) = offered(&r, 4).await;
    let args = calibrate_args("upper-ford", 120);
    // The offset is in the sealed state now; the client answers only the URL.
    let only_url = |state: Value| {
        json!({
            "inputResponses": { "sign_off": { "action": "accept" } },
            "requestState": state,
        })
    };
    let again = call(
        &r.client,
        ADA,
        "calibrate_gauge",
        args.clone(),
        only_url(state_of(&out)),
        &both_modes(),
    )
    .await;
    let result = &again["result"];
    assert_eq!(result["resultType"], "input_required", "{again}");
    assert!(result["inputRequests"].get("offset").is_none(), "{again}");
    assert_eq!(ticket_of(&again), ticket_of(&out), "the same ticket");
    sign_off(&r, &ticket_of(&again)).await;
    let done = call(
        &r.client,
        ADA,
        "calibrate_gauge",
        args,
        only_url(state_of(&again)),
        &both_modes(),
    )
    .await;
    assert_eq!(completed(&done)["offset_cm"], 4);
}

#[tokio::test]
async fn a_declined_offset_cancels_the_calibration() {
    let r = reader();
    let (first, second) = offered(&r, 3).await;
    let ticket = ticket_of(&second);
    let out = call(
        &r.client,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        json!({
            "inputResponses": { "offset": { "action": "decline" } },
            "requestState": state_of(&first),
        }),
        &both_modes(),
    )
    .await;
    assert_eq!(out["result"]["isError"], true, "{out}");
    r.client
        .post(&format!("/sign-off/{}", ticket.as_str()))
        .form(&grace_form())
        .send()
        .await
        .assert_status(404);
}

/// Regression: answers with no sealed state reach the handler. Autumn
/// checks a state only when the client sends one, so the tool itself must
/// demand the state. Without it, a client could skip round 1.
#[tokio::test]
async fn answers_without_a_sealed_state_start_round_one_again() {
    let r = reader();
    let out = call(
        &r.client,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        json!({ "inputResponses": answers(3) }),
        &both_modes(),
    )
    .await;
    assert_eq!(out["result"]["resultType"], "input_required", "{out}");
}

/// Regression: a ticket is used once, so the same retry cannot apply the
/// calibration twice.
#[tokio::test]
async fn a_completed_state_cannot_complete_again() {
    let r = reader();
    let (first, second) = offered(&r, 2).await;
    sign_off(&r, &ticket_of(&second)).await;
    let args = calibrate_args("upper-ford", 120);
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        args.clone(),
        state_of(&first),
        2,
    )
    .await;
    let _ = completed(&out);
    let again = retry(&r, ADA, "calibrate_gauge", args, state_of(&first), 2).await;
    assert_eq!(again["result"]["resultType"], "input_required", "{again}");
    assert!(
        again["result"]["inputRequests"].get("offset").is_some(),
        "round 1 again, with a new ticket: {again}"
    );
    assert_ne!(state_of(&again), state_of(&first), "a new state");
}

/// Round 1, then round 2 with `offset_cm`. The desk holds the values
/// now, and round 2 shows the sign-off URL.
async fn offered(r: &Reader, offset_cm: i64) -> (Value, Value) {
    let first = first_round(r).await;
    let second = retry(
        r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state_of(&first),
        offset_cm,
    )
    .await;
    (first, second)
}

/// Review round 2: the hydrologist signs off on the values the desk
/// holds. A retry with the round-1 state and another offset after the
/// sign-off is refused.
#[tokio::test]
async fn an_offset_that_changes_after_the_sign_off_is_refused() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    let args = calibrate_args("upper-ford", 120);
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        args.clone(),
        state_of(&first),
        300,
    )
    .await;
    assert_eq!(out["result"]["isError"], true, "{out}");
    let text = out["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("differ"), "{out}");
    // The values that the hydrologist saw still complete.
    let done = retry(&r, ADA, "calibrate_gauge", args, state_of(&second), -7).await;
    assert_eq!(completed(&done)["offset_cm"], -7, "{done}");
}

// ── refused replays (I-8) ───────────────────────────────────────────────

#[tokio::test]
async fn a_replay_by_another_caller_is_refused() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    let out = retry(
        &r,
        MALLORY,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state_of(&first),
        -7,
    )
    .await;
    assert_refused(&out, "belongs to another call");
}

#[tokio::test]
async fn a_replay_into_another_tool_is_refused() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    let out = retry(
        &r,
        ADA,
        "read_gauge",
        json!({ "station": "upper-ford" }),
        state_of(&first),
        -7,
    )
    .await;
    assert_refused(&out, "belongs to another call");
}

#[tokio::test]
async fn a_replay_with_other_arguments_is_refused() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    for args in [
        calibrate_args("upper-ford", 121),
        calibrate_args("lower-weir", 120),
    ] {
        let out = retry(&r, ADA, "calibrate_gauge", args, state_of(&first), -7).await;
        assert_refused(&out, "belongs to another call");
    }
}

#[tokio::test]
async fn the_same_arguments_in_another_key_order_are_the_same_call() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    let reordered = json!({ "body": { "observed_cm": 120 }, "station": "upper-ford" });
    let out = retry(&r, ADA, "calibrate_gauge", reordered, state_of(&first), -7).await;
    assert_eq!(completed(&out)["corrected_cm"], 113);
}

#[tokio::test]
async fn a_replay_after_the_expiry_is_refused() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    let ttl = u64::try_from(autumn_web::mcp::STATE_TTL_SECS).expect("ttl");
    r.clock.advance(Duration::from_secs(ttl + 1));
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state_of(&first),
        -7,
    )
    .await;
    assert_refused(&out, "it has expired");
}

#[tokio::test]
async fn a_replay_at_the_last_second_of_the_ttl_completes() {
    let r = reader();
    let (first, second) = offered(&r, -7).await;
    sign_off(&r, &ticket_of(&second)).await;
    let ttl = u64::try_from(autumn_web::mcp::STATE_TTL_SECS).expect("ttl");
    r.clock.advance(Duration::from_secs(ttl));
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state_of(&first),
        -7,
    )
    .await;
    assert_eq!(completed(&out)["corrected_cm"], 113);
}

/// Regression: the first version changed the last character, which can
/// carry pad bits. Then the token did not decode, and the server answered
/// "not a sealed state" for some state lengths. Each observed stage here
/// gives another state length.
#[tokio::test]
async fn a_tampered_state_is_refused() {
    let r = reader();
    for observed in [1, 12, 123, 1234, 12_345, 123_456, 1_234_567, 12_345_678] {
        let first = call(
            &r.client,
            ADA,
            "calibrate_gauge",
            calibrate_args("upper-ford", observed),
            json!({}),
            &both_modes(),
        )
        .await;
        let token = tamper(state_of(&first).as_str().expect("token"));
        let out = retry(
            &r,
            ADA,
            "calibrate_gauge",
            calibrate_args("upper-ford", observed),
            json!(token),
            -7,
        )
        .await;
        assert_refused(&out, "the seal does not open");
    }
}

#[tokio::test]
async fn a_state_that_is_not_a_seal_is_refused() {
    let r = reader();
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        json!("not-a-seal"),
        -7,
    )
    .await;
    assert_refused(&out, "not a sealed state");
}

// ── the sign-off page ───────────────────────────────────────────────────

#[tokio::test]
async fn the_sign_off_page_names_the_station_and_shows_the_values() {
    let r = reader();
    let (_, second) = offered(&r, -7).await;
    let ticket = ticket_of(&second);
    let page = r
        .client
        .get(&format!("/sign-off/{}", ticket.as_str()))
        .send()
        .await;
    page.assert_status(200);
    page.assert_body_contains("upper-ford");
    page.assert_body_contains("120 cm");
    page.assert_body_contains("-7 cm");
    page.assert_body_contains("113 cm");
}

#[tokio::test]
async fn an_unknown_or_malformed_ticket_has_no_sign_off_page() {
    let r = reader();
    let unknown = SignOffTicket::from_bytes([9; 16]);
    for path in [
        format!("/sign-off/{}", unknown.as_str()),
        "/sign-off/xyz".to_owned(),
    ] {
        r.client.get(&path).send().await.assert_status(404);
        r.client
            .post(&path)
            .form(&grace_form())
            .send()
            .await
            .assert_status(404);
    }
}

// ── who may call and who may sign off ───────────────────────────────────

/// security#4: the MCP client holds the sign-off URL. The URL alone, a
/// caller token or a cross-site form post does not sign off. Only a desk
/// key does.
#[tokio::test]
async fn the_sign_off_url_alone_does_not_sign_off() {
    let r = reader();
    let (first, second) = offered(&r, 5).await;
    let path = format!("/sign-off/{}", ticket_of(&second).as_str());
    r.client
        .post(&path)
        .form("")
        .send()
        .await
        .assert_status(401);
    r.client
        .post(&path)
        .header("authorization", ADA)
        .form("")
        .send()
        .await
        .assert_status(401);
    r.client
        .post(&path)
        .form(&format!("desk_key={ADA_TOKEN}"))
        .send()
        .await
        .assert_status(401);
    r.client
        .post(&path)
        .header("origin", "https://evil.example")
        .form("desk_key=guess-guess-guess-guess")
        .send()
        .await
        .assert_status(401);
    let no_body = r.client.post(&path).send().await;
    assert!(no_body.status.is_client_error(), "{:?}", no_body.status);
    // Still no sign-off: the retry asks for it again.
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state_of(&first),
        5,
    )
    .await;
    assert_eq!(out["result"]["resultType"], "input_required", "{out}");
    assert!(
        out["result"]["inputRequests"].get("sign_off").is_some(),
        "{out}"
    );
}

#[tokio::test]
async fn the_sign_off_page_asks_for_a_desk_key() {
    let r = reader();
    let (_, second) = offered(&r, 5).await;
    let page = r
        .client
        .get(&format!("/sign-off/{}", ticket_of(&second).as_str()))
        .send()
        .await;
    page.assert_status(200);
    page.assert_body_contains(r#"type="password""#);
    page.assert_body_contains(r#"name="desk_key""#);
}

/// security#4: a self-chosen `Authorization` value is not a credential.
#[tokio::test]
async fn an_unknown_caller_is_refused() {
    let r = reader();
    for caller in ["Bearer ada", "Bearer nobody", "", "Basic YWRhOmFkYQ=="] {
        for (tool, args) in [
            ("calibrate_gauge", calibrate_args("upper-ford", 120)),
            ("read_gauge", json!({ "station": "upper-ford" })),
        ] {
            let out = call(&r.client, caller, tool, args, json!({}), &both_modes()).await;
            assert_eq!(out["result"]["isError"], true, "{caller:?} {tool}: {out}");
            assert!(out["result"].get("requestState").is_none(), "{out}");
        }
    }
    let direct = r
        .client
        .post("/api/stations/upper-ford/calibrate")
        .json(&json!({ "observed_cm": 1 }))
        .send()
        .await;
    assert_eq!(direct.status.as_u16(), 401);
}

/// security#6: a direct HTTP call cannot finish, so it opens no ticket.
/// A flood of them does not close an open ticket.
#[tokio::test]
async fn direct_calls_open_no_ticket_and_close_none() {
    let r = reader();
    let (_, second) = offered(&r, 5).await;
    for _ in 0..1025 {
        let resp = r
            .client
            .post("/api/stations/upper-ford/calibrate")
            .header("authorization", ADA)
            .json(&json!({ "observed_cm": 1 }))
            .send()
            .await;
        assert_eq!(resp.status.as_u16(), 428);
    }
    sign_off(&r, &ticket_of(&second)).await;
}

/// security#6: one caller cannot close the open tickets of another.
#[tokio::test]
async fn one_caller_cannot_close_the_tickets_of_another() {
    let r = reader();
    let (first, second) = offered(&r, 1).await;
    for _ in 0..=MAX_OPEN_TICKETS_PER_CALLER {
        let out = call(
            &r.client,
            MALLORY,
            "calibrate_gauge",
            calibrate_args("upper-ford", 1),
            json!({}),
            &both_modes(),
        )
        .await;
        assert_eq!(out["result"]["resultType"], "input_required", "{out}");
    }
    sign_off(&r, &ticket_of(&second)).await;
    let out = retry(
        &r,
        ADA,
        "calibrate_gauge",
        calibrate_args("upper-ford", 120),
        state_of(&first),
        1,
    )
    .await;
    assert_eq!(completed(&out)["signed_off_by"], "grace");
}
