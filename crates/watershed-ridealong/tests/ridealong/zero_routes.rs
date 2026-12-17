//! The zero-route boot (changelog "Changed", not one of the 62 "Added"
//! entries): an app with no `.routes()` call starts and serves `/health`
//! and its merged router.

use crate::common::House;

#[test]
fn an_app_with_only_a_merged_router_boots_and_serves() {
    let house = House::start("", &[], |_| {});
    let health = house.http("GET", "/health", &[]);
    assert_eq!(health.status, 200, "{health:?}\n{}", house.log());
    let reading = house.http("GET", "/reading", &[]);
    assert_eq!(reading.status, 200, "{reading:?}");
    assert_eq!(reading.json()["stage_cm"], 142);
}

#[test]
fn a_path_outside_the_merged_router_is_404() {
    let house = House::start("", &[], |_| {});
    assert_eq!(house.http("GET", "/readings", &[]).status, 404);
}
