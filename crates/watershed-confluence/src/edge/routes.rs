//! Origin-only routes beside the edge pages.
//!
//! The key file, the publish target, sign-in and field notes. The edge
//! never serves these. An edge node can forward sign-in and notes;
//! [`super::local`] refuses the others when they come through a node.

use std::collections::BTreeMap;

use autumn_web::prelude::*;
use autumn_web::reexports::axum::http::HeaderMap;
use basin::ids::StationSlug;
use serde::Deserialize;

use super::publish::{PublishEntry, PublishTarget, Shard};
use super::session::SessionRecord;
use super::{PublishReport, SESSION_SHARD, SESSION_TTL, edge, now_secs};

/// The longest reader name.
pub const USER_MAX_LEN: usize = 64;
/// The header with the admin token (the `admin_token` of the seed file).
pub const ADMIN_HEADER: &str = "x-watershed-admin-token";

/// Every station view as text, by key: the `--kv` file of
/// `autumn edge serve`.
///
/// # Errors
///
/// 503 before the edge is installed.
#[get("/api/edge/kv")]
#[public]
pub async fn api_edge_kv(
    State(state): State<AppState>,
) -> AutumnResult<Json<BTreeMap<String, String>>> {
    Ok(Json(edge(&state)?.snapshot()))
}

/// A publish target: the edge host and its secret.
#[derive(Debug, Deserialize)]
pub struct TargetRequest {
    /// The edge host, `http://host:port`.
    pub url: String,
    /// The publish secret.
    pub secret: String,
}

/// Set the publish target, then publish every view to it. The caller sends
/// the admin token in [`ADMIN_HEADER`]. The target is a loopback host or a
/// host in `WATERSHED_EDGE_HOSTS`.
///
/// # Errors
///
/// 401 without the admin token; 422 for a bad target; 503 before the edge
/// is installed.
#[post("/api/edge/target")]
#[public]
pub async fn api_edge_target(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<TargetRequest>,
) -> AutumnResult<Json<Vec<PublishReport>>> {
    let edge = edge(&state)?;
    let token = headers
        .get(ADMIN_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !edge.check_admin(token) {
        return Err(AutumnError::unauthorized_msg(format!(
            "send the admin token of the edge seed file in `{ADMIN_HEADER}`"
        )));
    }
    let target = PublishTarget::new(&req.url, &req.secret)
        .map_err(|e| AutumnError::unprocessable_msg(e.to_string()))?;
    edge.check_target_host(&target)
        .map_err(|e| AutumnError::unprocessable_msg(e.to_string()))?;
    edge.set_target(target);
    Ok(Json(edge.sync().await))
}

/// The sign-in form.
#[derive(Debug, Deserialize)]
pub struct SignIn {
    /// The reader's name.
    pub user: String,
    /// The reader's password.
    #[serde(default)]
    pub password: String,
}

fn valid_user(user: &str) -> bool {
    (1..=USER_MAX_LEN).contains(&user.len())
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `true` when the browser says another site sent the request.
fn cross_site(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"cross-site"))
}

/// Sign the seeded reader in: check the password, give the session a new
/// id, store its record, and publish the record to the edge store. Then go
/// to the reader page.
///
/// The new id stops session fixation: a cookie set before sign-in never
/// carries the claims. The record of the old id, if any, is removed.
///
/// # Errors
///
/// 401 for a wrong name or password; 403 for a cross-site form; 422 for a
/// bad name; 503 before the edge is installed.
#[post("/me/session")]
#[public]
pub async fn me_session(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Form(form): Form<SignIn>,
) -> AutumnResult<Redirect> {
    let edge = edge(&state)?;
    if cross_site(&headers) {
        return Err(AutumnError::forbidden_msg(
            "a sign-in must come from this site",
        ));
    }
    if !valid_user(&form.user) {
        return Err(AutumnError::unprocessable_msg(format!(
            "a reader name has 1 to {USER_MAX_LEN} letters, digits, '-', '_' or '.'"
        )));
    }
    if !edge.check_account(&form.user, &form.password) {
        return Err(AutumnError::unauthorized_msg(
            "wrong reader name or password",
        ));
    }
    let old_id = session.id().await;
    session.rotate_id().await;
    session.insert("user_id", form.user.clone()).await;
    let id = session.id().await;
    let record = SessionRecord::new(
        form.user,
        vec!["reader".to_owned()],
        now_secs().saturating_add(SESSION_TTL.as_secs()),
    );
    let mut entries = Vec::new();
    if let Some(old_key) = edge.sign_out(&old_id) {
        entries.push(PublishEntry::delete(old_key.as_str()));
    }
    let key = edge.sign_in(&id, &record);
    entries.push(PublishEntry::put(key.as_str(), record.to_bytes()));
    if let Ok(shard) = Shard::new(SESSION_SHARD) {
        edge.publish(shard, entries).await;
    }
    Ok(Redirect::to(watershed_estuary::ME_PATH))
}

/// A field note for the hydrologist.
#[derive(Debug, Deserialize)]
pub struct Note {
    /// The text.
    pub note: String,
}

/// Take a field note. This is the write that the station page form sends.
///
/// # Errors
///
/// 404 for a path that is not a station slug; 422 for a note longer than
/// [`super::MAX_NOTE_LEN`] bytes; 503 before the edge is installed.
#[post("/s/{slug}/notes")]
#[public]
pub async fn station_note(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Form(form): Form<Note>,
) -> AutumnResult<Redirect> {
    let edge = edge(&state)?;
    let slug = StationSlug::new(slug)
        .map_err(|e| AutumnError::not_found_msg(format!("no such station: {e}")))?;
    let path = watershed_estuary::station_path(slug.as_str());
    edge.add_note(slug, form.note)
        .map_err(|e| AutumnError::unprocessable_msg(e.to_string()))?;
    Ok(Redirect::to(&path))
}
