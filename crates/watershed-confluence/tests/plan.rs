//! The supervisor plan: one identity per member, explicit peer lists, relay off.

#![allow(clippy::expect_used, reason = "test helpers")]

use std::collections::BTreeSet;

use basin::river::River;
use watershed_confluence::plan::{MemberKind, Plan};

fn plan(dir: &std::path::Path) -> Plan {
    Plan::create(dir, &River::watershed()).expect("plan")
}

fn env<'a>(vars: &'a [(String, String)], key: &str) -> Option<&'a str> {
    vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[test]
fn eight_members_and_one_stranger() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    assert_eq!(
        plan.members().len(),
        8,
        "six stations, a standby, a confluence"
    );
    let stations = plan
        .members()
        .iter()
        .filter(|m| matches!(m.kind, MemberKind::Station(_)))
        .count();
    assert_eq!(stations, 6);
    assert_eq!(plan.stranger().kind, MemberKind::Stranger);
}

#[test]
fn every_identity_is_distinct_and_has_its_own_key_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let all: Vec<_> = plan
        .members()
        .iter()
        .chain([plan.stranger(), plan.operator()])
        .collect();
    let ids: BTreeSet<_> = all.iter().map(|m| m.id.clone()).collect();
    let keys: BTreeSet<_> = all.iter().map(|m| m.key_path.clone()).collect();
    let ports: BTreeSet<_> = all.iter().map(|m| m.udp_port).collect();
    assert_eq!(ids.len(), all.len());
    assert_eq!(keys.len(), all.len());
    assert_eq!(ports.len(), all.len());
    for m in &all {
        assert_eq!(m.id.len(), 64, "an endpoint id is 64 hex characters");
        assert!(m.key_path.exists());
    }
}

#[cfg(unix)]
#[test]
fn key_files_are_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    for m in plan.members() {
        let mode = std::fs::metadata(&m.key_path)
            .expect("key")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{} key is readable by others", m.name);
    }
}

#[test]
fn a_second_plan_in_the_same_dir_keeps_the_identities() {
    let dir = tempfile::tempdir().expect("tempdir");
    let a: Vec<_> = plan(dir.path())
        .members()
        .iter()
        .map(|m| m.id.clone())
        .collect();
    let b: Vec<_> = plan(dir.path())
        .members()
        .iter()
        .map(|m| m.id.clone())
        .collect();
    assert_eq!(a, b);
}

#[test]
fn station_env_lists_every_member_and_never_the_stranger() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let alder = plan.member("alder").expect("alder");
    let vars = plan.env_for(alder);
    let allowed = env(&vars, "AUTUMN_IROH__ALLOWED_PEERS").expect("allowed peers");
    for m in plan.members() {
        assert!(allowed.contains(&m.id), "alder must allow {}", m.name);
    }
    assert!(!allowed.contains(&plan.stranger().id));
    let seeds = env(&vars, "AUTUMN_CLUSTER__SEED_PEERS").expect("seeds");
    assert!(!seeds.contains(&plan.stranger().id));
    assert!(!seeds.contains(&alder.id), "a member does not seed itself");
    assert_eq!(env(&vars, "AUTUMN_CLUSTER__TRANSPORT"), Some("iroh"));
    assert_eq!(env(&vars, "AUTUMN_IROH__SERVE_APP"), Some("true"));
    assert_eq!(env(&vars, "WATERSHED_SLUG"), Some("alder"));
    let cedar = plan.member("cedar").expect("cedar");
    assert_eq!(
        env(&vars, "WATERSHED_DOWNSTREAM"),
        Some(format!("iroh://{}@127.0.0.1:{}", cedar.id, cedar.udp_port).as_str())
    );
    assert!(
        env(&vars, "AUTUMN_SERVER__UNIX_SOCKET").is_some(),
        "no TCP listener"
    );
}

#[test]
fn nothing_leaves_the_machine_by_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    for m in plan.members().iter().chain([plan.stranger()]) {
        let vars = plan.env_for(m);
        assert_eq!(
            env(&vars, "AUTUMN_IROH__RELAY"),
            Some("disabled"),
            "{}",
            m.name
        );
        assert_eq!(env(&vars, "AUTUMN_IROH__ADDRESS_LOOKUP"), Some("static"));
        let bind = env(&vars, "AUTUMN_IROH__BIND_ADDR").expect("bind");
        assert!(bind.starts_with("127.0.0.1:"), "{bind}");
    }
}

#[test]
fn the_mouth_has_no_downstream_and_the_standby_no_slug() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let fen = plan.env_for(plan.member("fen").expect("fen"));
    assert_eq!(env(&fen, "WATERSHED_DOWNSTREAM"), None);
    let standby = plan.env_for(plan.member("standby").expect("standby"));
    assert_eq!(env(&standby, "WATERSHED_ROLE"), Some("standby"));
    assert_eq!(env(&standby, "WATERSHED_SLUG"), None);
}

#[test]
fn the_stranger_has_the_secret_but_is_on_no_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let vars = plan.env_for(plan.stranger());
    assert_eq!(env(&vars, "WATERSHED_ROLE"), Some("stranger"));
    let alder = plan.env_for(plan.member("alder").expect("alder"));
    assert_eq!(
        env(&vars, "AUTUMN_CLUSTER__SECRET"),
        env(&alder, "AUTUMN_CLUSTER__SECRET"),
        "identity, not the secret, keeps it out"
    );
    assert_eq!(env(&vars, "AUTUMN_IROH__SERVE_APP"), Some("false"));
}

#[test]
fn the_confluence_url_of_a_station_is_an_iroh_url() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let elm = plan.member("elm").expect("elm");
    assert_eq!(
        plan.iroh_url(elm),
        format!("iroh://{}@127.0.0.1:{}", elm.id, elm.udp_port)
    );
}

#[test]
fn the_operator_is_listed_but_is_no_member() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let op = plan.operator();
    assert_eq!(op.kind, MemberKind::Operator);
    assert!(plan.members().iter().all(|m| m.id != op.id));
    let vars = plan.env_for(plan.member("cedar").expect("cedar"));
    assert!(
        env(&vars, "AUTUMN_IROH__ALLOWED_PEERS")
            .expect("allowed")
            .contains(&op.id)
    );
    assert!(
        !env(&vars, "AUTUMN_CLUSTER__SEED_PEERS")
            .expect("seeds")
            .contains(&op.id)
    );
}

#[cfg(unix)]
#[test]
fn env_files_are_owner_only_and_hold_the_plan() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    plan.write_env_files().expect("write");
    let path = dir.path().join("env").join("alder.env");
    let mode = std::fs::metadata(&path).expect("env").permissions().mode();
    assert_eq!(mode & 0o077, 0);
    let body = std::fs::read_to_string(path).expect("read");
    assert!(body.contains("WATERSHED_SLUG=alder\n"));
}
