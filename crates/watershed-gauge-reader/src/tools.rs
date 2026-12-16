//! The MCP tools and the sign-off page.
//!
//! `calibrate_gauge` pauses with two input requests: a form for the datum
//! offset and a URL for the sign-off. Autumn seals the handler state and
//! refuses a replay with another caller, tool, argument set or an expired
//! seal before the handler runs. The handler adds two rules that Autumn
//! does not enforce: it continues only with a sealed state, and it reads
//! the sign-off from the desk, not from the client's answer.

use std::sync::Arc;

use autumn_web::mcp::{InputRequired, McpInput};
use autumn_web::prelude::*;
use autumn_web::reexports::axum::response::{IntoResponse, Response};
use basin::ids::StationSlug;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::desk::{
    Calibration, DeskError, GaugeDesk, MAX_OFFSET_CM, OffsetCm, SignOffTicket, TICKET_BYTES,
    TicketStatus,
};

/// The key of the offset form.
pub const OFFSET_KEY: &str = "offset";
/// The key of the sign-off URL.
pub const SIGN_OFF_KEY: &str = "sign_off";
/// The field of the offset form.
pub const OFFSET_FIELD: &str = "offset_cm";

/// The body of a calibration call.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct CalibrationRequest {
    /// The stage that the reader sees on the staff gauge, in centimetres.
    pub observed_cm: u32,
}

/// The handler state that the seal carries from one round to the next.
#[derive(Debug, Serialize, Deserialize)]
struct Paused {
    ticket: SignOffTicket,
    offset_cm: Option<OffsetCm>,
}

/// What the client answered for the offset.
enum OffsetAnswer {
    /// A valid offset.
    Valid(OffsetCm),
    /// No answer yet.
    Missing,
    /// An answer that is not a valid offset. The text says why.
    Invalid(String),
}

fn desk(state: &AppState) -> Result<Arc<GaugeDesk>, Response> {
    state.extension::<GaugeDesk>().ok_or_else(|| {
        AutumnError::service_unavailable_msg("the gauge desk is not installed").into_response()
    })
}

fn station_slug(text: String) -> Result<StationSlug, Response> {
    StationSlug::new(text).map_err(|e| AutumnError::bad_request_msg(e.to_string()).into_response())
}

fn offset_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            OFFSET_FIELD: {
                "type": "integer",
                "title": "Datum offset (cm)",
                "minimum": -MAX_OFFSET_CM,
                "maximum": MAX_OFFSET_CM,
            },
        },
        "required": [OFFSET_FIELD],
    })
}

fn read_offset(input: &McpInput) -> OffsetAnswer {
    if !input.accepted(OFFSET_KEY) {
        return OffsetAnswer::Missing;
    }
    let value = input
        .response(OFFSET_KEY)
        .and_then(|r| r.get("content"))
        .and_then(|c| c.get(OFFSET_FIELD));
    value.and_then(Value::as_i64).map_or_else(
        || OffsetAnswer::Invalid(format!("{OFFSET_FIELD} must be a whole number")),
        |cm| match OffsetCm::new(cm) {
            Ok(offset) => OffsetAnswer::Valid(offset),
            Err(err) => OffsetAnswer::Invalid(err.to_string()),
        },
    )
}

/// Ask for what is still missing. The state keeps the ticket and a valid
/// offset, so the next round asks only for the rest.
fn ask(
    desk: &GaugeDesk,
    station: &StationSlug,
    paused: &Paused,
    offset_problem: Option<&str>,
    signed: bool,
) -> Response {
    let mut asked = InputRequired::new();
    if paused.offset_cm.is_none() {
        let lead = offset_problem.map_or_else(String::new, |p| format!("{p}. "));
        asked = asked.elicit_form(
            OFFSET_KEY,
            format!(
                "{lead}Enter the datum offset of the {} stage gauge, in centimetres.",
                station.as_str()
            ),
            offset_schema(),
        );
    }
    if !signed {
        asked = asked.elicit_url(
            SIGN_OFF_KEY,
            format!(
                "A hydrologist signs off the calibration of {}.",
                station.as_str()
            ),
            desk.sign_off_url(&paused.ticket),
        );
    }
    let state = serde_json::to_value(paused).unwrap_or(Value::Null);
    asked.state(state).into_response()
}

fn new_ticket(state: &AppState) -> SignOffTicket {
    let mut bytes = [0u8; TICKET_BYTES];
    state.entropy().fill_bytes(&mut bytes);
    SignOffTicket::from_bytes(bytes)
}

fn cancelled(input: &McpInput) -> bool {
    [OFFSET_KEY, SIGN_OFF_KEY]
        .iter()
        .any(|key| matches!(input.action(key), Some("decline" | "cancel")))
}

/// Calibrate the stage gauge of a station.
///
/// # Errors
///
/// `InputRequired` (428 on a direct call) until the offset and the
/// sign-off are in. 400 for a bad station slug. 409 when the reader
/// declines. 503 when the desk is not installed.
#[post("/api/stations/{station}/calibrate")]
#[api_doc(
    mcp,
    summary = "Calibrate the stage gauge of a station. The tool asks for the datum offset and a hydrologist's sign-off first."
)]
#[public]
pub async fn calibrate_gauge(
    State(state): State<AppState>,
    Path(station): Path<String>,
    input: McpInput,
    Json(request): Json<CalibrationRequest>,
) -> Result<Json<Calibration>, Response> {
    let station = station_slug(station)?;
    let desk = desk(&state)?;
    let paused = input
        .state()
        .and_then(|v| serde_json::from_value::<Paused>(v.clone()).ok())
        .filter(|p| desk.status(&p.ticket, &station).is_some());
    let Some(mut paused) = paused else {
        // No sealed state of an open ticket: this is round 1, whatever
        // answers the client sent.
        let ticket = new_ticket(&state);
        desk.open(&ticket, &station);
        let paused = Paused {
            ticket,
            offset_cm: None,
        };
        return Err(ask(&desk, &station, &paused, None, false));
    };
    if cancelled(&input) {
        desk.drop_ticket(&paused.ticket);
        return Err(
            AutumnError::conflict_msg("the reader cancelled the calibration").into_response(),
        );
    }
    let mut problem = None;
    if paused.offset_cm.is_none() {
        match read_offset(&input) {
            OffsetAnswer::Valid(offset) => paused.offset_cm = Some(offset),
            OffsetAnswer::Missing => {}
            OffsetAnswer::Invalid(why) => problem = Some(why),
        }
    }
    let signed = desk.status(&paused.ticket, &station) == Some(TicketStatus::SignedOff);
    match paused.offset_cm {
        Some(offset) if signed => desk
            .complete(&paused.ticket, &station, request.observed_cm, offset)
            .map(Json)
            .map_err(|e| AutumnError::conflict_msg(e.to_string()).into_response()),
        _ => Err(ask(&desk, &station, &paused, problem.as_deref(), signed)),
    }
}

/// The latest calibration of a station.
///
/// # Errors
///
/// 400 for a bad slug, 404 when the station has no calibration.
#[get("/api/stations/{station}/calibration")]
#[api_doc(
    mcp,
    summary = "Read the latest calibration of a station's stage gauge."
)]
#[public]
pub async fn read_gauge(
    State(state): State<AppState>,
    Path(station): Path<String>,
) -> Result<Json<Calibration>, Response> {
    let station = station_slug(station)?;
    desk(&state)?.latest(&station).map(Json).ok_or_else(|| {
        AutumnError::not_found_msg("this station has no calibration").into_response()
    })
}

fn open_ticket(desk: &GaugeDesk, text: &str) -> Result<(SignOffTicket, StationSlug), Response> {
    let not_found = || AutumnError::not_found_msg(DeskError::UnknownTicket.to_string());
    let ticket = SignOffTicket::parse(text).map_err(|_| not_found().into_response())?;
    let station = desk
        .station_of(&ticket)
        .ok_or_else(|| not_found().into_response())?;
    Ok((ticket, station))
}

/// The sign-off page of one ticket.
///
/// # Errors
///
/// 404 when the ticket is not open.
#[get("/sign-off/{ticket}")]
#[public]
pub async fn sign_off_page(
    State(state): State<AppState>,
    Path(ticket): Path<String>,
) -> Result<Markup, Response> {
    let desk = desk(&state)?;
    let (ticket, station) = open_ticket(&desk, &ticket)?;
    Ok(html! {
        h1 { "Sign off a gauge calibration" }
        p { "Station: " strong { (station.as_str()) } }
        form method="post" action={ "/sign-off/" (ticket.as_str()) } {
            button type="submit" { "Sign off" }
        }
    })
}

/// Sign off one ticket.
///
/// # Errors
///
/// 404 when the ticket is not open.
#[post("/sign-off/{ticket}")]
#[public]
pub async fn sign_off(
    State(state): State<AppState>,
    Path(ticket): Path<String>,
) -> Result<Markup, Response> {
    let desk = desk(&state)?;
    let (ticket, _) = open_ticket(&desk, &ticket)?;
    let station = desk
        .sign_off(&ticket)
        .map_err(|e| AutumnError::not_found_msg(e.to_string()).into_response())?;
    Ok(html! {
        h1 { "Signed off" }
        p { "The calibration of " strong { (station.as_str()) } " has a sign-off. Return to the agent." }
    })
}
