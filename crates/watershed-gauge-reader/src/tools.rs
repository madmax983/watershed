//! The MCP tools and the sign-off page.
//!
//! `calibrate_gauge` pauses with two input requests: first a form for the
//! datum offset, then a URL for the sign-off. The desk stores the offset
//! and the observed stage on the ticket before the URL is shown, so the
//! hydrologist signs off those values. Autumn seals the handler state and
//! refuses a replay with another caller, tool, argument set or an expired
//! seal before the handler runs. The handler adds rules that Autumn does
//! not enforce: a caller needs a known bearer token, the call continues
//! only with a sealed state, and the tool reads the sign-off from the desk,
//! not from the client's answer. Only a call that can finish opens a
//! ticket. Only a hydrologist with a desk key can sign off.

use std::sync::Arc;

use autumn_web::mcp::{InputRequired, McpInput};
use autumn_web::prelude::*;
use autumn_web::reexports::axum::http::{HeaderMap, header};
use autumn_web::reexports::axum::response::{IntoResponse, Response};
use autumn_web::security::{CsrfFormField, CsrfToken};
use basin::ids::StationSlug;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::access::{Access, CallerId, HydrologistId, bearer};
use crate::desk::{
    Calibration, DeskError, GaugeDesk, MAX_OFFSET_CM, OffsetCm, SignOffTicket, TICKET_BYTES,
    TicketStatus, Values,
};

/// The key of the offset form.
pub const OFFSET_KEY: &str = "offset";
/// The key of the sign-off URL.
pub const SIGN_OFF_KEY: &str = "sign_off";
/// The field of the offset form.
pub const OFFSET_FIELD: &str = "offset_cm";
/// The field of the desk key on the sign-off form.
pub const DESK_KEY_FIELD: &str = "desk_key";

/// The body of the sign-off form.
#[derive(Debug, Deserialize)]
pub struct SignOffForm {
    /// The desk key of the hydrologist. Empty when the form has no key.
    #[serde(default)]
    pub desk_key: String,
}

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

fn access(state: &AppState) -> Result<Arc<Access>, Response> {
    state.extension::<Access>().ok_or_else(|| {
        AutumnError::service_unavailable_msg("the keyrings are not installed").into_response()
    })
}

/// The caller that holds the bearer token of the request.
async fn caller(state: &AppState, headers: &HeaderMap) -> Result<CallerId, Response> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(bearer)
        .unwrap_or_default();
    access(state)?.callers.verify(token).await.ok_or_else(|| {
        AutumnError::unauthorized_msg("a known caller token is required").into_response()
    })
}

/// The hydrologist that holds `desk_key`.
async fn hydrologist(state: &AppState, desk_key: &str) -> Result<HydrologistId, Response> {
    access(state)?
        .hydrologists
        .verify(desk_key.trim())
        .await
        .ok_or_else(|| {
            AutumnError::unauthorized_msg("a hydrologist's desk key is required").into_response()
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
/// offset, so the next round asks only for the rest. The sign-off URL
/// comes only once the ticket holds the offset. With no paused state the
/// call cannot finish: the answer has the start URL and no state.
fn ask(
    desk: &GaugeDesk,
    station: &StationSlug,
    paused: Option<&Paused>,
    offset_problem: Option<&str>,
    signed: bool,
) -> Response {
    let mut asked = InputRequired::new();
    if paused.is_none_or(|p| p.offset_cm.is_none()) {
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
    let offset_in = paused.is_some_and(|p| p.offset_cm.is_some());
    if !signed && (paused.is_none() || offset_in) {
        asked = asked.elicit_url(
            SIGN_OFF_KEY,
            format!(
                "A hydrologist signs off the calibration of {}.",
                station.as_str()
            ),
            paused.map_or_else(|| desk.start_url(), |p| desk.sign_off_url(&p.ticket)),
        );
    }
    match paused.and_then(|p| serde_json::to_value(p).ok()) {
        Some(state) => asked.state(state).into_response(),
        None => asked.into_response(),
    }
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
/// 401 with no known caller token. `InputRequired` (428 on a direct call)
/// until the offset and the sign-off are in. 400 for a bad station slug.
/// 409 when the reader declines, or when the offset differs from the
/// offset on the ticket. 503 when the desk is not installed.
#[post("/api/stations/{station}/calibrate")]
#[api_doc(
    mcp,
    summary = "Calibrate the stage gauge of a station. The tool asks for the datum offset and a hydrologist's sign-off first."
)]
#[public]
pub async fn calibrate_gauge(
    State(state): State<AppState>,
    Path(station): Path<String>,
    headers: HeaderMap,
    input: McpInput,
    Json(request): Json<CalibrationRequest>,
) -> Result<Json<Calibration>, Response> {
    let caller = caller(&state, &headers).await?;
    let station = station_slug(station)?;
    let desk = desk(&state)?;
    let paused = input
        .state()
        .and_then(|v| serde_json::from_value::<Paused>(v.clone()).ok())
        .filter(|p| desk.status(&p.ticket, &station).is_some());
    let Some(mut paused) = paused else {
        // No sealed state of an open ticket: this is round 1, whatever
        // answers the client sent. A client with no URL elicitation (a
        // direct HTTP call too) cannot finish, so it opens no ticket.
        if !input.supports_url_elicitation() {
            return Err(ask(&desk, &station, None, None, false));
        }
        let ticket = new_ticket(&state);
        desk.open(&ticket, &station, &caller);
        let paused = Paused {
            ticket,
            offset_cm: None,
        };
        return Err(ask(&desk, &station, Some(&paused), None, false));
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
            OffsetAnswer::Valid(offset) => {
                let values = Values {
                    observed_cm: request.observed_cm,
                    offset,
                };
                desk.set_values(&paused.ticket, &station, values)
                    .map_err(conflict)?;
                paused.offset_cm = Some(offset);
            }
            OffsetAnswer::Missing => {}
            OffsetAnswer::Invalid(why) => problem = Some(why),
        }
    }
    let signed = desk.status(&paused.ticket, &station) == Some(TicketStatus::SignedOff);
    match paused.offset_cm {
        Some(offset) if signed => desk
            .complete(&paused.ticket, &station, request.observed_cm, offset)
            .map(Json)
            .map_err(conflict),
        _ => Err(ask(
            &desk,
            &station,
            Some(&paused),
            problem.as_deref(),
            signed,
        )),
    }
}

/// The latest calibration of a station.
///
/// # Errors
///
/// 401 with no known caller token, 400 for a bad slug, 404 when the
/// station has no calibration.
#[get("/api/stations/{station}/calibration")]
#[api_doc(
    mcp,
    summary = "Read the latest calibration of a station's stage gauge."
)]
#[public]
pub async fn read_gauge(
    State(state): State<AppState>,
    Path(station): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Calibration>, Response> {
    caller(&state, &headers).await?;
    let station = station_slug(station)?;
    desk(&state)?.latest(&station).map(Json).ok_or_else(|| {
        AutumnError::not_found_msg("this station has no calibration").into_response()
    })
}

fn conflict(err: DeskError) -> Response {
    AutumnError::conflict_msg(err.to_string()).into_response()
}

fn open_ticket(desk: &GaugeDesk, text: &str) -> Result<(SignOffTicket, StationSlug), Response> {
    let not_found = || AutumnError::not_found_msg(DeskError::UnknownTicket.to_string());
    let ticket = SignOffTicket::parse(text).map_err(|_| not_found().into_response())?;
    let station = desk
        .station_of(&ticket)
        .ok_or_else(|| not_found().into_response())?;
    Ok((ticket, station))
}

/// The page for a call that cannot finish: it names what a sign-off needs.
#[get("/sign-off")]
#[public]
pub async fn sign_off_start() -> Markup {
    html! {
        h1 { "Sign off a gauge calibration" }
        p {
            "A sign-off needs a ticket. Start the calibration from an MCP client "
            "that supports URL elicitation. Then open the link that it shows."
        }
    }
}

/// The sign-off page of one ticket. It shows the values to sign off, and
/// the form asks for a desk key. A ticket with no values has no form.
///
/// # Errors
///
/// 404 when the ticket is not open.
#[get("/sign-off/{ticket}")]
#[public]
pub async fn sign_off_page(
    State(state): State<AppState>,
    Path(ticket): Path<String>,
    csrf: Option<CsrfToken>,
    csrf_field: Option<CsrfFormField>,
) -> Result<Markup, Response> {
    let desk = desk(&state)?;
    let (ticket, station) = open_ticket(&desk, &ticket)?;
    let Some(values) = desk.values(&ticket) else {
        return Ok(html! {
            h1 { "Sign off a gauge calibration" }
            p { "Station: " strong { (station.as_str()) } }
            p { "The agent has not sent the datum offset yet. There is nothing to sign off." }
        });
    };
    Ok(html! {
        h1 { "Sign off a gauge calibration" }
        p { "Station: " strong { (station.as_str()) } }
        dl {
            dt { "Observed stage" } dd { (values.observed_cm) " cm" }
            dt { "Datum offset" } dd { (values.offset.get()) " cm" }
            dt { "Corrected stage" } dd { (values.corrected_cm()) " cm" }
        }
        form method="post" action={ "/sign-off/" (ticket.as_str()) } {
            @if let (Some(token), Some(field)) = (&csrf, &csrf_field) {
                input type="hidden" name=(field.0) value=(token.token());
            }
            label {
                "Desk key "
                input type="password" name=(DESK_KEY_FIELD) autocomplete="current-password" required;
            }
            button type="submit" { "Sign off" }
        }
    })
}

/// A hydrologist signs off one ticket with a desk key. The desk records
/// who signed off.
///
/// # Errors
///
/// 401 with no valid desk key. 404 when the ticket is not open. 409 when
/// the ticket holds no values yet.
#[post("/sign-off/{ticket}")]
#[public]
pub async fn sign_off(
    State(state): State<AppState>,
    Path(ticket): Path<String>,
    Form(form): Form<SignOffForm>,
) -> Result<Markup, Response> {
    let hydrologist = hydrologist(&state, &form.desk_key).await?;
    let desk = desk(&state)?;
    let (ticket, _) = open_ticket(&desk, &ticket)?;
    let station = desk.sign_off(&ticket, &hydrologist).map_err(|e| match e {
        DeskError::NoValues => conflict(e),
        _ => AutumnError::not_found_msg(e.to_string()).into_response(),
    })?;
    Ok(html! {
        h1 { "Signed off" }
        p {
            "The calibration of " strong { (station.as_str()) } " has a sign-off by "
            strong { (hydrologist.as_str()) } ". Return to the agent."
        }
    })
}
