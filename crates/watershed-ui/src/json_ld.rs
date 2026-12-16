//! Schema.org structured data for a station page.
//!
//! This crate cannot depend on `autumn-web` (the capsule builds for wasm), so
//! it builds the node with `serde_json`. The shape matches
//! `autumn_web::json_ld::JsonLd`.

use maud::{Markup, PreEscaped, html};
use serde_json::{Value, json};

use crate::views::StationView;

/// The station as a schema.org `Place`.
#[must_use]
pub fn value(v: &StationView) -> Value {
    let description = v.latest.as_ref().map_or_else(
        || "No reading yet.".to_owned(),
        |g| {
            format!(
                "Stage {} cm, discharge {} L/s at {}.",
                g.stage_cm, g.discharge_lps, g.at
            )
        },
    );
    json!({
        "@context": "https://schema.org",
        "@type": "Place",
        "@id": format!("/s/{}", v.slug),
        "name": v.name,
        "identifier": v.slug.as_str(),
        "url": format!("/s/{}", v.slug),
        "description": description,
        "geo": {
            "@type": "GeoCoordinates",
            "latitude": v.latitude,
            "longitude": v.longitude,
        },
    })
}

/// The `<script type="application/ld+json">` block.
///
/// `<`, `>` and `&` are escaped as JSON unicode escapes, so the text cannot
/// close the element.
#[must_use]
pub fn script(v: &StationView) -> Markup {
    let raw = value(v).to_string();
    let safe = raw
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    html! { script type="application/ld+json" { (PreEscaped(safe)) } }
}
