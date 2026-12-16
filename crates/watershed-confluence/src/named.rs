//! Named clients over iroh (entry 20).
//!
//! The plan gives the confluence's `[http.client.base_urls]` one alias per
//! process that serves the app: its name and its `iroh://` URL. A named
//! client (`Client::named`) calls that process with a relative path. The
//! alias also names the peer for the iroh client gate. A process with no
//! alias is called by its absolute URL, and then only `[iroh]
//! allowed_peers` can let the call out.

use std::collections::BTreeMap;

use autumn_web::config::AutumnConfig;
use autumn_web::http::Client;
use autumn_web::prelude::*;
use serde::Serialize;

use crate::gauges::CALL_TIMEOUT;
use crate::supervisor::Supervisor;

/// Put `urls` into `[http.client.base_urls]`. An alias that the config
/// sets already keeps its value.
pub fn add_base_urls(config: &mut AutumnConfig, urls: &BTreeMap<String, String>) {
    for (name, url) in urls {
        config
            .http
            .client
            .base_urls
            .entry(name.clone())
            .or_insert_with(|| url.clone());
    }
}

/// What one process said when the confluence called its `/whoami`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Whoami {
    /// The process.
    pub name: String,
    /// `base_urls` when the alias gave the base URL, else `absolute`.
    pub via: String,
    /// The URL that the named client got.
    pub url: String,
    /// `true` if the process answered with a success status.
    pub ok: bool,
    /// The answer (the endpoint id that the process saw), or the error.
    pub detail: String,
}

/// Call process `name`'s `/whoami` through the named client `name`.
///
/// # Errors
///
/// 404 for a name that is not in the plan; 503 before the supervisor is
/// installed.
#[get("/api/whoami/{name}")]
#[public]
pub async fn api_whoami(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> AutumnResult<Json<Whoami>> {
    let console = state
        .extension::<crate::console::Console>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the console is not installed"))?;
    let supervisor: &Supervisor = &console.supervisor;
    let member = supervisor
        .plan()
        .member(&name)
        .ok_or_else(|| AutumnError::not_found_msg(format!("no process named {name}")))?;
    let aliased = state
        .extension::<AutumnConfig>()
        .is_some_and(|c| c.http.client.base_urls.contains_key(&name));
    let (via, url) = if aliased {
        ("base_urls", "/whoami".to_owned())
    } else {
        let base = supervisor.plan().iroh_url(member);
        ("absolute", format!("{base}/whoami"))
    };
    let client = Client::from_state(&state).named(&name);
    let (ok, detail) = match tokio::time::timeout(CALL_TIMEOUT, client.get(&url).send()).await {
        Ok(Ok(resp)) => (resp.is_success(), resp.text()),
        Ok(Err(err)) => (false, err.to_string()),
        Err(_) => (false, format!("no answer in {CALL_TIMEOUT:?}")),
    };
    Ok(Json(Whoami {
        name,
        via: via.to_owned(),
        url,
        ok,
        detail,
    }))
}
