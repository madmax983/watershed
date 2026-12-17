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

use super::sessions::{
    EXPIRES_KEY, READER_ROLE, ROLES_KEY, SESSION_SHARD, SESSION_TTL, SHARD_KEY, USER_KEY,
};
use super::target::EdgeTarget;
use super::{PublishReport, edge, now_secs};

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
    /// The edge host: `https://host[:port]`, or `http` on loopback.
    pub url: String,
    /// The publish secret, 16 bytes or more.
    pub secret: String,
}

/// Set the publish target, then publish every view to it.
///
/// The next session save publishes to it too. The caller sends the admin
/// token in [`ADMIN_HEADER`]. The target is `https`, or `http` on loopback,
/// and its host is loopback or in `WATERSHED_EDGE_HOSTS`.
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
    let target = EdgeTarget::new(&req.url, &req.secret)
        .map_err(|e| AutumnError::unprocessable_msg(e.to_string()))?;
    edge.set_checked_target(target)
        .map_err(|e| AutumnError::unprocessable_msg(e.to_string()))?;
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
/// id, and put the reader, the role, the shard and the expiry in it. Then
/// go to the reader page.
///
/// The session store publishes the record on save, when a target is set.
/// A failed or timed-out publish is logged; the edge then sends the
/// reader to the origin.
///
/// The new id stops session fixation: a cookie set before sign-in never
/// carries the claims. The rotation deletes the record of the old id when
/// the current target can hold it live. If that delete fails or times out,
/// Autumn keeps the old session and answers 503. There is no sign-out
/// route.
///
/// # Errors
///
/// 401 for a wrong name or password; 403 for a cross-site form; 422 for a
/// bad name; 503 before the edge is installed or when the edge refuses or
/// does not answer the delete of the old record.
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
    let expires_at = now_secs().saturating_add(SESSION_TTL.as_secs());
    session.rotate_id().await;
    session.insert(USER_KEY, form.user).await;
    session.insert(ROLES_KEY, READER_ROLE).await;
    session.insert(SHARD_KEY, SESSION_SHARD).await;
    session.insert(EXPIRES_KEY, expires_at.to_string()).await;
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
    let path = watershed_estuary::station_path(&slug);
    edge.add_note(slug, form.note)
        .map_err(|e| AutumnError::unprocessable_msg(e.to_string()))?;
    Ok(Redirect::to(&path))
}
