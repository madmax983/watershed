//! Entries 5 and 7: the station and reading pages carry schema.org data
//! built with `JsonLd`, escaped for a `<script>` element.

use autumn_web::json_ld::JsonLd;
use autumn_web::test::TestApp;
use serde_json::Value;
use watershed_headwaters::pages::{self, place, reading_dataset, station_view};

fn json_ld_blocks(html: &str) -> Vec<Value> {
    let open = r#"<script type="application/ld+json">"#;
    html.split(open)
        .skip(1)
        .filter_map(|rest| rest.split_once("</script>").map(|(json, _)| json))
        .map(|json| serde_json::from_str(json).expect("valid JSON-LD"))
        .collect()
}

#[tokio::test]
async fn the_station_page_is_a_place() {
    let client = TestApp::new().routes(pages::routes()).build();
    let res = client.get("/s/cedar").send().await;
    res.assert_ok();
    let blocks = json_ld_blocks(&res.text());
    assert_eq!(blocks.len(), 1, "{}", res.text());
    assert_eq!(blocks[0]["@type"], "Place");
    assert_eq!(blocks[0]["@context"], "https://schema.org");
    assert_eq!(blocks[0]["geo"]["@type"], "GeoCoordinates");
    assert!(blocks[0]["geo"]["latitude"].is_number());
}

#[tokio::test]
async fn an_unknown_station_is_404() {
    let client = TestApp::new().routes(pages::routes()).build();
    client.get("/s/nowhere").send().await.assert_status(404);
    client
        .get("/s/Not%20A%20Slug")
        .send()
        .await
        .assert_status(404);
}

#[tokio::test]
async fn the_reading_page_is_a_dataset_about_the_place() {
    let client = TestApp::new().routes(pages::routes()).build();
    let res = client.get("/s/cedar/readings/0").send().await;
    res.assert_ok();
    let blocks = json_ld_blocks(&res.text());
    assert_eq!(blocks.len(), 1, "{}", res.text());
    assert_eq!(blocks[0]["@type"], "Dataset");
    assert_eq!(blocks[0]["spatialCoverage"]["@type"], "Place");
    assert!(blocks[0]["name"].is_string());
    assert!(blocks[0]["description"].is_string());
}

#[tokio::test]
async fn a_reading_out_of_range_is_404() {
    let client = TestApp::new().routes(pages::routes()).build();
    let count = station_view("cedar").expect("cedar").recent.len();
    client
        .get(&format!("/s/cedar/readings/{count}"))
        .send()
        .await
        .assert_status(404);
}

#[tokio::test]
async fn the_index_links_every_station() {
    let client = TestApp::new().routes(pages::routes()).build();
    let res = client.get("/").send().await;
    res.assert_ok();
    for slug in ["alder", "birch", "cedar", "dunlin", "elm", "fen"] {
        assert!(res.text().contains(&format!("/s/{slug}")), "{slug}");
    }
}

/// The UI crate builds the same node with `serde_json`, for the capsule.
#[test]
fn the_ui_crate_node_equals_the_json_ld_node() {
    for slug in ["alder", "cedar", "fen"] {
        let view = station_view(slug).expect("station");
        assert_eq!(watershed_ui::json_ld::value(&view), place(&view).to_value());
    }
}

/// A name that tries to close the script element stays inside it.
#[test]
fn a_hostile_name_is_escaped() {
    let mut view = station_view("cedar").expect("cedar");
    view.name = "Cedar</script><script>alert(1)</script> & co".into();
    let html = place(&view).render().into_string();
    assert_eq!(html.matches("</script>").count(), 1, "{html}");
    assert!(!html.contains("<script>alert"), "{html}");
    let ui = watershed_ui::json_ld::script(&view).into_string();
    assert_eq!(ui.matches("</script>").count(), 1, "{ui}");
    let json = html
        .trim_start_matches(r#"<script type="application/ld+json">"#)
        .trim_end_matches("</script>");
    let back: Value = serde_json::from_str(json).expect("JSON");
    assert_eq!(back["name"], view.name.as_str());
}

/// Boundary: a null value removes a property.
#[test]
fn a_null_value_removes_the_property() {
    let node = JsonLd::new("Place")
        .set("name", "x")
        .set("name", Value::Null);
    assert!(node.get("name").is_none());
    assert!(!node.has_properties());
}

#[test]
fn the_reading_node_names_its_place() {
    let view = station_view("elm").expect("elm");
    let node = reading_dataset(&view, 0).expect("a reading");
    assert_eq!(node.schema_type(), Some("Dataset"));
    assert_eq!(
        node.get("spatialCoverage").and_then(|p| p.get("name")),
        Some(&Value::from(view.name.clone()))
    );
    assert!(reading_dataset(&view, view.recent.len()).is_none());
}
