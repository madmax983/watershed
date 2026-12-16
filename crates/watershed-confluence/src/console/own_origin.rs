//! A console write must come from the console's own page.
//!
//! The control routes take no token. Without a check, a page on another
//! site could send a plain form to them, and the browser would deliver it.
//! A browser says who sent each request: `Sec-Fetch-Site`, and `Origin` on
//! each `POST`. [`OwnOrigin`] refuses a request that another origin sent.
//! A client that is not a browser (the drill, curl, the tests) sends
//! neither header, so it passes.
//!
//! The rule is the rule of Autumn's method override:
//!
//! 1. `same-origin` or `none` passes.
//! 2. `same-site` passes only with an `Origin` equal to the `Host`. Another
//!    port on the same host is the same site, but not the same origin.
//! 3. Any other `Sec-Fetch-Site` fails.
//! 4. With no `Sec-Fetch-Site`, an `Origin` must equal the `Host`.
//! 5. With neither header, the request passes.

use autumn_web::prelude::*;
use autumn_web::reexports::axum::extract::FromRequestParts;
use autumn_web::reexports::http::header::{HOST, ORIGIN};
use autumn_web::reexports::http::{HeaderMap, request::Parts};

/// The answer to a request from another origin.
pub const REFUSAL: &str = "a console action must come from the console page";

/// Proof that no other origin sent this request. Put it in the arguments of
/// each control route; it answers 403 before the handler runs.
#[derive(Debug, Clone, Copy)]
pub struct OwnOrigin;

impl<S: Send + Sync> FromRequestParts<S> for OwnOrigin {
    type Rejection = AutumnError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        if from_another_origin(&parts.headers) {
            Err(AutumnError::forbidden_msg(REFUSAL))
        } else {
            Ok(Self)
        }
    }
}

/// `true` when the browser headers show that another origin sent the
/// request. See the module doc for the rule.
#[must_use]
pub fn from_another_origin(headers: &HeaderMap) -> bool {
    let site = headers
        .get("sec-fetch-site")
        .map(|v| v.to_str().unwrap_or_default().trim().to_ascii_lowercase());
    let origin = headers.get(ORIGIN).map(|v| v.to_str().unwrap_or_default());
    match (site.as_deref(), origin) {
        (Some("same-origin" | "none"), _) | (None, None) => false,
        (Some("same-site") | None, Some(origin)) => !is_own(origin, headers),
        _ => true,
    }
}

/// `true` when `origin` names the host that the request went to.
fn is_own(origin: &str, headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let origin = origin.trim();
    let authority = ["http://", "https://"].iter().find_map(|scheme| {
        origin
            .get(..scheme.len())
            .filter(|s| s.eq_ignore_ascii_case(scheme))
            .and_then(|_| origin.get(scheme.len()..))
    });
    authority.is_some_and(|a| !a.is_empty() && !a.contains('/') && a.eq_ignore_ascii_case(host))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, value.parse().expect("a header value"));
        }
        map
    }

    #[test]
    fn the_origin_must_name_the_host_with_its_port() {
        let own = |origin| {
            !from_another_origin(&headers(&[("host", "127.0.0.1:3000"), ("origin", origin)]))
        };
        assert!(own("http://127.0.0.1:3000"));
        assert!(own("HTTPS://127.0.0.1:3000"));
        assert!(!own("http://127.0.0.1:3001"));
        assert!(!own("http://127.0.0.1:3000/"));
        assert!(!own("http://127.0.0.1"));
        assert!(!own("file://127.0.0.1:3000"));
        assert!(!own("null"));
        assert!(from_another_origin(&headers(&[(
            "origin",
            "http://127.0.0.1:3000"
        )])));
    }

    #[test]
    fn an_unknown_fetch_site_fails() {
        assert!(from_another_origin(&headers(&[("sec-fetch-site", "x")])));
        assert!(!from_another_origin(&headers(&[(
            "sec-fetch-site",
            "Same-Origin"
        )])));
    }
}
