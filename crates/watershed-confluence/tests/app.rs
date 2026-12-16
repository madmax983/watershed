//! The confluence app: its config and its errors.
#![allow(clippy::expect_used, reason = "tests")]

use autumn_web::config::ConfigLoader as _;
use watershed_confluence::overlay::OverlayEnv;
use watershed_confluence::plan::Plan;
use watershed_confluence::supervisor::Supervisor;
use watershed_confluence::{AppError, ConfluenceLoader};

fn dev() -> OverlayEnv {
    OverlayEnv::new([("AUTUMN_PROFILE".to_owned(), "dev".to_owned())])
}

#[tokio::test]
async fn the_confluence_allows_no_cross_origin_reads_even_in_dev() {
    let config = ConfluenceLoader::new(dev()).load().await.expect("config");
    assert!(
        config.cors.allowed_origins.is_empty(),
        "{:?}",
        config.cors.allowed_origins
    );
}

#[test]
fn the_app_error_is_a_typed_error() {
    let err: AppError = AppError::NoConfluence;
    assert_eq!(err.to_string(), "the plan has no confluence");
    let _: &dyn std::error::Error = &err;
}

#[test]
fn the_app_builds_for_a_plan_with_a_confluence() {
    let dir = tempfile::tempdir().expect("dir");
    let plan = Plan::create(dir.path(), &basin::river::River::watershed()).expect("plan");
    let supervisor = std::sync::Arc::new(Supervisor::new(plan, "watershed-station".into()));
    let built: Result<_, AppError> =
        watershed_confluence::app(supervisor, &watershed_confluence::edge::Edge::default());
    assert!(built.is_ok());
}
