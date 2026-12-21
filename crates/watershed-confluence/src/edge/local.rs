//! The control routes answer only a local caller.
//!
//! The confluence serves the edge routes, the console, the supervisor and
//! the `/api` routes on one listener. An edge node sends each request that
//! it does not serve to that listener, so it would carry the control routes
//! too. Both edge hosts (`autumn edge serve` and the JS host) set
//! `x-forwarded-host` and `x-forwarded-proto` on each request they forward.
//! This layer refuses a control route when the request has a forwarded
//! header, or when the peer is not a loopback address. The edge routes stay
//! open.

use std::net::{IpAddr, SocketAddr};

use autumn_web::reexports::axum;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};

use super::seed::SecretDigest;

/// The Cloudflare Worker adds this header to reader requests sent to Fly.
pub const ORIGIN_HEADER: &str = "x-watershed-edge-origin";

/// The headers that show a request came through a proxy.
pub const FORWARDED_HEADERS: [&str; 6] = [
    "forwarded",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-real-ip",
    "via",
];

/// `true` for a route that an edge node may send to the origin: a station
/// page and its notes, the reader routes, static files and the CSRF token.
#[must_use]
pub fn is_edge_route(path: &str) -> bool {
    if matches!(path, "/me/stations" | "/me/session" | "/_autumn/csrf") {
        return true;
    }
    if path.starts_with("/static/") {
        return true;
    }
    let Some(rest) = path.strip_prefix("/s/") else {
        return false;
    };
    let slug = rest.strip_suffix("/notes").unwrap_or(rest);
    !slug.is_empty() && !slug.contains('/')
}

/// `true` when the request has one of [`FORWARDED_HEADERS`].
#[must_use]
pub fn is_forwarded(headers: &HeaderMap) -> bool {
    FORWARDED_HEADERS.iter().any(|h| headers.contains_key(*h))
}

/// `true` when a request for `path` may reach its handler. `peer` is
/// `None` when the server gives no peer address (an in-process test app).
#[must_use]
pub fn allows(path: &str, headers: &HeaderMap, peer: Option<IpAddr>) -> bool {
    OriginAccess::default().permits(path, headers, peer)
}

/// The optional Worker credential for proxied requests. Control routes
/// always require a direct loopback request, even with the credential.
#[derive(Clone, Debug, Default)]
pub struct OriginAccess(Option<SecretDigest>);

impl OriginAccess {
    /// Only the Worker and direct loopback clients may reach the reader routes.
    #[must_use]
    pub fn locked(secret: &str) -> Self {
        Self(Some(SecretDigest::of(secret)))
    }

    /// Apply the reader and control route policy before the handler runs.
    #[must_use]
    pub fn permits(&self, path: &str, headers: &HeaderMap, peer: Option<IpAddr>) -> bool {
        if !is_forwarded(headers) && peer.is_none_or(|ip| ip.to_canonical().is_loopback()) {
            return true;
        }
        is_edge_route(path)
            && self.0.as_ref().is_none_or(|secret| {
                let mut values = headers.get_all(ORIGIN_HEADER).iter();
                match (values.next().and_then(|v| v.to_str().ok()), values.next()) {
                    (Some(value), None) => secret.matches(value),
                    _ => false,
                }
            })
    }
}

/// The middleware: a 403 for a control route that a local caller did not
/// send directly. Install it with `axum::middleware::from_fn(local_only)`.
pub async fn local_only(request: Request, next: Next) -> Response {
    protect_origin(State(OriginAccess::default()), request, next).await
}

/// Check the origin access policy and strip the Worker header before dispatch.
pub async fn protect_origin(
    State(access): State<OriginAccess>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip());
    if access.permits(request.uri().path(), request.headers(), peer) {
        request.headers_mut().remove(ORIGIN_HEADER);
        return next.run(request).await;
    }
    (
        StatusCode::FORBIDDEN,
        "this route is unavailable to this caller\n",
    )
        .into_response()
}
