//! Origin-only routes beside the edge pages: the key file, the publish
//! target, sign-in and field notes. The edge never serves these.

use std::collections::BTreeMap;

use autumn_web::prelude::*;
use basin::ids::StationSlug;
use serde::Deserialize;

use super::publish::{PublishEntry, PublishTarget, Shard};
use super::session::SessionRecord;
use super::{PublishReport, SESSION_SHARD, SESSION_TTL, edge, now_secs};

/// The longest reader name.
pub const USER_MAX_LEN: usize = 64;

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

/// Set the publish target, then publish every view to it.
///
/// # Errors
///
/// 422 for a bad target; 503 before the edge is installed.
#[post("/api/edge/target")]
#[public]
pub async fn api_edge_target(
    State(state): State<AppState>,
    Json(req): Json<TargetRequest>,
) -> AutumnResult<Json<Vec<PublishReport>>> {
    let edge = edge(&state)?;
    let target = PublishTarget::new(&req.url, &req.secret)
        .map_err(|e| AutumnError::unprocessable_msg(e.to_string()))?;
    edge.set_target(target);
    Ok(Json(edge.publish_all().await))
}

/// The sign-in form.
#[derive(Debug, Deserialize)]
pub struct SignIn {
    /// The reader's name.
    pub user: String,
}

fn valid_user(user: &str) -> bool {
    (1..=USER_MAX_LEN).contains(&user.len())
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Sign a reader in: start a session, store its record, and publish the
/// record to the edge store. Then go to the reader page.
///
/// # Errors
///
/// 422 for a bad name; 503 before the edge is installed.
#[post("/me/session")]
#[public]
pub async fn me_session(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<SignIn>,
) -> AutumnResult<Redirect> {
    let edge = edge(&state)?;
    if !valid_user(&form.user) {
        return Err(AutumnError::unprocessable_msg(format!(
            "a reader name has 1 to {USER_MAX_LEN} letters, digits, '-', '_' or '.'"
        )));
    }
    session.insert("user_id", form.user.clone()).await;
    session.touch().await;
    let id = session.id().await;
    let record = SessionRecord::new(
        form.user,
        vec!["reader".to_owned()],
        now_secs().saturating_add(SESSION_TTL.as_secs()),
    );
    let key = edge.sign_in(&id, &record);
    if let Ok(shard) = Shard::new(SESSION_SHARD) {
        let entry = PublishEntry::put(key.as_str(), record.to_bytes());
        edge.publish(shard, vec![entry]).await;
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
/// 404 for a path that is not a station slug; 503 before the edge is
/// installed.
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
    edge.add_note(slug, form.note);
    Ok(Redirect::to(&path))
}
