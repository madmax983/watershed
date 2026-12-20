//! The supervisor plan: one identity per member, explicit peer lists, relay off.

#![allow(clippy::expect_used, reason = "test helpers")]

use std::collections::BTreeSet;

use basin::ids::StationSlug;
use basin::river::River;
use watershed_confluence::plan::{MemberKind, Pacing, Plan, PlanError};

fn plan(dir: &std::path::Path) -> Plan {
    Plan::create(dir, &River::watershed()).expect("plan")
}

fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("slug")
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
fn shared_cpu_paces_all_members_and_keeps_local_defaults() {
    let dir = tempfile::tempdir().expect("tempdir");
    let local = plan(dir.path());
    let shared = Plan::create_with_pacing(dir.path(), &River::watershed(), Pacing::SharedCpu)
        .expect("shared CPU plan");
    for (plan, push, suspicion, log) in [
        (&local, "250", "1500", "info,autumn_web::iroh=debug"),
        (&shared, "3000", "18000", "warn,autumn_web::iroh=debug"),
    ] {
        for member in plan.members() {
            let vars = plan.env_for(member);
            assert_eq!(env(&vars, "AUTUMN_CLUSTER__PUSH_INTERVAL_MS"), Some(push));
            assert_eq!(
                env(&vars, "AUTUMN_CLUSTER__SUSPICION_TIMEOUT_MS"),
                Some(suspicion)
            );
            assert_eq!(env(&vars, "AUTUMN_IROH__RELAY"), Some("disabled"));
            assert_eq!(env(&vars, "AUTUMN_LOG__LEVEL"), Some(log));
        }
    }
}

#[test]
fn shared_cpu_bounds_the_live_restore_window_for_stations_and_takeovers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let local = plan(dir.path());
    let shared = Plan::create_with_pacing(dir.path(), &River::watershed(), Pacing::SharedCpu)
        .expect("shared CPU plan");
    for (plan, hours, snapshot_seconds) in [(&local, None, None), (&shared, Some("1"), Some("300"))]
    {
        for station in plan.members().iter().filter_map(|member| member.slug()) {
            let member = plan.member(station.as_str()).expect("station member");
            for vars in [
                plan.env_for(member),
                plan.successor_env(station).expect("takeover"),
            ] {
                assert_eq!(env(&vars, "AUTUMN_REPLICATION__RETENTION_HOURS"), hours);
                assert_eq!(
                    env(&vars, "AUTUMN_REPLICATION__SNAPSHOT_INTERVAL_SECS"),
                    snapshot_seconds
                );
            }
        }
    }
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

/// Act 3: each station keeps its readings in its own fleets, replicated to
/// one local path, under a slot ownership on its own control database.
#[test]
fn a_station_has_two_fleets_replicated_to_the_run_dir() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let vars = plan.env_for(plan.member("alder").expect("alder"));
    let data = dir.path().join("data");
    let control = format!(
        "sqlite://{}",
        data.join("alder").join("control.db").display()
    );
    assert_eq!(env(&vars, "AUTUMN_DATABASE__URL"), Some(control.as_str()));
    // Regression: SQLite does not make the directory, and boot failed.
    assert!(data.join("alder").is_dir(), "the control directory exists");
    assert_eq!(env(&vars, "AUTUMN_DATABASE__FLEET__MODE"), Some("tenant"));
    let root = data.join("volumes").join("alder");
    assert_eq!(
        env(&vars, "AUTUMN_DATABASE__FLEET__ROOT"),
        Some(root.join("fleet").display().to_string().as_str())
    );
    assert_eq!(
        env(&vars, "WATERSHED_HYDRO_ROOT"),
        Some(root.join("hydro").display().to_string().as_str()),
        "the hydro fleet has its own root"
    );
    assert_eq!(
        env(&vars, "AUTUMN_DATABASE__FLEET__OWNERSHIP__OWNER"),
        Some("alder")
    );
    assert_eq!(
        env(&vars, "AUTUMN_DATABASE__FLEET__RESTORE_MISSING"),
        Some("true")
    );
    assert_eq!(env(&vars, "AUTUMN_REPLICATION__ENABLED"), Some("true"));
    assert_eq!(
        env(&vars, "AUTUMN_REPLICATION__PATH"),
        Some(data.join("replicas").display().to_string().as_str())
    );
    assert_eq!(env(&vars, "AUTUMN_REPLICATION__PREFIX"), Some("alder"));
    let shutdown: u64 = env(&vars, "AUTUMN_SERVER__SHUTDOWN_TIMEOUT_SECS")
        .and_then(|v| v.parse().ok())
        .expect("a shutdown budget");
    assert!(shutdown >= 5, "the hydro shutdown hook needs time");
}

#[test]
fn the_standby_waits_with_no_fleet_and_the_confluence_has_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    for name in ["standby", "confluence"] {
        let vars = plan.env_for(plan.member(name).expect("member"));
        assert_eq!(env(&vars, "AUTUMN_DATABASE__FLEET__ROOT"), None, "{name}");
        assert_eq!(env(&vars, "AUTUMN_REPLICATION__ENABLED"), None, "{name}");
    }
    assert_eq!(
        env(&plan.env_for(plan.stranger()), "AUTUMN_DATABASE__URL"),
        None
    );
}

/// The standby takes over a station: the station's slug, control database
/// and replica prefix, on the standby's own volume and identity.
#[test]
fn a_successor_serves_the_station_from_the_standby_volume() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let birch = plan.member("birch").expect("birch");
    let standby = plan.member("standby").expect("standby");
    let vars = plan
        .successor_env(&slug("birch"))
        .expect("birch is a station");
    let own = plan.env_for(birch);
    assert_eq!(env(&vars, "WATERSHED_ROLE"), Some("station"));
    assert_eq!(env(&vars, "WATERSHED_SLUG"), Some("birch"));
    assert_eq!(
        env(&vars, "WATERSHED_DOWNSTREAM"),
        env(&own, "WATERSHED_DOWNSTREAM")
    );
    assert_eq!(
        env(&vars, "AUTUMN_DATABASE__URL"),
        env(&own, "AUTUMN_DATABASE__URL")
    );
    assert_eq!(env(&vars, "AUTUMN_REPLICATION__PREFIX"), Some("birch"));
    assert_eq!(
        env(&vars, "AUTUMN_DATABASE__FLEET__OWNERSHIP__OWNER"),
        Some("standby")
    );
    assert_eq!(
        env(&vars, "AUTUMN_DATABASE__FLEET__RESTORE_MISSING"),
        Some("true")
    );
    let root = dir.path().join("data").join("volumes").join("standby");
    assert_eq!(
        env(&vars, "AUTUMN_DATABASE__FLEET__ROOT"),
        Some(root.join("fleet").display().to_string().as_str())
    );
    assert_eq!(
        env(&vars, "AUTUMN_IROH__SECRET_KEY_PATH"),
        Some(standby.key_path.display().to_string().as_str()),
        "the standby keeps its own identity"
    );
    assert_eq!(env(&vars, "AUTUMN_CLUSTER__NODE_ID"), Some("standby"));
    assert_eq!(plan.volume_dir("standby"), root);
}

#[test]
fn only_a_station_has_a_successor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    assert!(plan.successor_env(&slug("standby")).is_none());
    assert!(plan.successor_env(&slug("confluence")).is_none());
    assert!(plan.successor_env(&slug("nowhere")).is_none());
}

/// Each station and the standby know the confluence: only it can move a
/// station's downstream (after a takeover or a giveback).
#[test]
fn stations_and_the_standby_take_wiring_from_the_confluence_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let confluence = plan.member("confluence").expect("confluence");
    for name in ["alder", "cedar", "fen", "standby"] {
        let vars = plan.env_for(plan.member(name).expect("member"));
        assert_eq!(
            env(&vars, "WATERSHED_CONFLUENCE"),
            Some(confluence.id.as_str()),
            "{name}"
        );
    }
    let vars = plan.successor_env(&slug("cedar")).expect("cedar");
    assert_eq!(
        env(&vars, "WATERSHED_CONFLUENCE"),
        Some(confluence.id.as_str())
    );
    assert_eq!(
        env(&plan.env_for(plan.stranger()), "WATERSHED_CONFLUENCE"),
        None
    );
}

#[test]
fn the_plan_knows_who_flows_into_whom() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    assert_eq!(
        plan.upstream_of(&slug("cedar")),
        [slug("alder"), slug("birch")]
    );
    assert!(plan.upstream_of(&slug("alder")).is_empty(), "a headwater");
    assert_eq!(plan.downstream_of(&slug("alder")), Some(&slug("cedar")));
    assert_eq!(plan.downstream_of(&slug("fen")), None, "the mouth");
}

/// `[http.client.base_urls]` of the confluence: one alias per process
/// that serves the app, each an `iroh://` URL. The stranger is not there.
#[test]
fn base_urls_name_each_process_that_serves_the_app() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = plan(dir.path());
    let urls = plan.base_urls();
    let names: BTreeSet<&str> = urls.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        BTreeSet::from(["alder", "birch", "cedar", "dunlin", "elm", "fen", "standby"])
    );
    let cedar = plan.member("cedar").expect("cedar");
    assert_eq!(urls.get("cedar"), Some(&plan.iroh_url(cedar)));
    assert!(!urls.values().any(|u| u.contains(&plan.stranger().id)));
}

/// A run directory of `len` bytes under `base`.
fn run_dir_of(base: &std::path::Path, len: usize) -> std::path::PathBuf {
    let base_len = base.as_os_str().len() + 1;
    assert!(len > base_len, "the base is too long for this test");
    base.join("r".repeat(len - base_len))
}

/// `<run dir>/sock/stranger.sock`: 19 bytes after the run directory.
const SOCKET_TAIL: usize = "/sock/stranger.sock".len();

#[test]
fn a_run_dir_whose_sockets_pass_the_sun_path_limit_is_refused() {
    // Regression: in CI a deep run directory gave 108-byte socket paths.
    // Those stations never listened, and the console showed them
    // starting for ever.
    let dir = tempfile::tempdir().expect("tempdir");
    let run = run_dir_of(dir.path(), 108 - SOCKET_TAIL);
    let err = Plan::create(&run, &River::watershed()).expect_err("the sockets are too long");
    assert!(
        matches!(&err, PlanError::SocketPath { len: 108, .. }),
        "{err}"
    );
    assert!(err.to_string().contains("107"), "{err}");
    assert!(!run.exists(), "a refused plan makes nothing");
}

#[test]
fn a_socket_path_of_107_bytes_is_accepted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let run = run_dir_of(dir.path(), 107 - SOCKET_TAIL);
    let plan = Plan::create(&run, &River::watershed()).expect("107 bytes fit");
    let longest = plan
        .members()
        .iter()
        .chain([plan.stranger()])
        .filter(|m| m.kind != MemberKind::Confluence)
        .map(|m| plan.socket_path(m).as_os_str().len())
        .max();
    assert_eq!(longest, Some(107));
}
