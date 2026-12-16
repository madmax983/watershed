//! Changelog entry 5: the station page carries a schema.org `Place`, the
//! node that `autumn_web::json_ld::JsonLd` builds, escaped for a script.
//!
//! `watershed-ui` builds the node with `serde_json` (it must build for
//! wasm). This test holds it to Autumn's `JsonLd` on the origin page.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use autumn_web::json_ld::JsonLd;
use edge_common::{origin, sample_view};
use proptest::prelude::*;
use watershed_confluence::edge::Edge;
use watershed_ui::StationView;

/// The node Autumn's builder makes for `view`.
fn autumn_node(view: &StationView) -> JsonLd {
    let description = view.latest.as_ref().map_or_else(
        || "No reading yet.".to_owned(),
        |g| {
            format!(
                "Stage {} cm, discharge {} L/s at {}.",
                g.stage_cm, g.discharge_lps, g.at
            )
        },
    );
    let path = format!("/s/{}", view.slug);
    JsonLd::new("Place")
        .id(path.clone())
        .set("name", &view.name)
        .set("identifier", view.slug.as_str())
        .set("url", path)
        .set("description", description)
        .set(
            "geo",
            JsonLd::node("GeoCoordinates")
                .set("latitude", view.latitude)
                .set("longitude", view.longitude),
        )
}

/// The JSON text of the page's `application/ld+json` script.
fn script_json(page: &str) -> String {
    let open = r#"<script type="application/ld+json">"#;
    let start = page.find(open).expect("a JSON-LD script") + open.len();
    let end = start + page[start..].find("</script>").expect("the end");
    page[start..end].to_owned()
}

async fn page_of(view: &StationView) -> String {
    let edge = Edge::default();
    let _ = edge.put_view(view);
    origin(&edge)
        .get(&format!("/s/{}", view.slug))
        .send()
        .await
        .text()
}

#[tokio::test]
async fn the_page_has_the_node_autumn_builds_byte_for_byte() {
    let mut view = sample_view("alder");
    view.name = "Alder </script><b>& co".into();
    let page = page_of(&view).await;
    assert!(
        page.contains(&autumn_node(&view).render().into_string()),
        "{page}"
    );
    assert!(!script_json(&page).contains('<'), "a stored `<` is escaped");
}

proptest! {
    /// Any name: the page's node reads back as Autumn's node.
    #[test]
    fn the_page_node_means_what_autumn_means(name in "[A-Za-z <>&\"'é\u{2028}\u{2029}/]{1,24}") {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut view = sample_view("cedar");
        view.name = name;
        let page = rt.block_on(page_of(&view));
        let parsed: serde_json::Value = serde_json::from_str(&script_json(&page)).expect("JSON");
        prop_assert_eq!(parsed, autumn_node(&view).to_value());
    }
}
