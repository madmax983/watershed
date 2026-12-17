//! Entries 16 and 17: the cluster on iroh. Members that seed each other
//! share one total; a node that no member knows is refused; the
//! `accept_any_iroh_peer` opt-in lets it in. The `reason="sender"` drop
//! counter is published at 0.

use std::time::Duration;

use crate::support::{Member, Station, TempDir, eventually, within};

const DEADLINE: Duration = Duration::from_secs(45);
const REFUSED: &str = "refused an iroh peer that this node does not know";

fn start(dir: &TempDir, m: &Member, seeds: &[&Member], extra: &[(&str, &str)]) -> Station {
    let mut vars = m.vars(seeds);
    vars.extend(
        extra
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    let s = Station::start(dir.path(), &m.name, &vars);
    s.wait_up();
    s
}

/// The value of one Prometheus sample line, by its exact series name.
fn sample(text: &str, series: &str) -> Option<f64> {
    text.lines()
        .find_map(|l| l.strip_prefix(series).map(str::trim))
        .and_then(|v| v.parse().ok())
}

#[test]
fn a_stranger_is_refused_and_members_share_one_total() {
    let dir = TempDir::new("cluster");
    let a = Member::new(dir.path(), "alpha");
    let b = Member::new(dir.path(), "beta");
    let c = Member::new(dir.path(), "gamma");
    let sa = start(&dir, &a, &[&b], &[]);
    let sb = start(&dir, &b, &[&a], &[]);
    eventually("two members on each side", DEADLINE, || {
        sa.sees("beta") && sb.sees("alpha")
    });

    // Entry 16: the counter converges over the iroh transport.
    let (status, body) = sa.request("POST", "/rain", Some(r#"{"mm":3}"#));
    assert_eq!(status, 200, "{body}");
    eventually("one total", DEADLINE, || {
        sa.total() > 0 && sa.total() == sb.total()
    });

    // Entry 17: gamma seeds alpha, but no member knows gamma.
    let sc = start(&dir, &c, &[&a], &[]);
    eventually("the refusal in alpha's log", DEADLINE, || {
        sa.log_text().contains(REFUSED)
    });
    assert!(!sa.sees("gamma"), "{:?}", sa.members());
    assert!(!sb.sees("gamma"), "{:?}", sb.members());
    assert_eq!(
        sc.members().len(),
        1,
        "gamma stays alone: {:?}",
        sc.members()
    );

    // Entry 16: the drop counters are published, and nobody forged a sender.
    let (status, prom) = sa.get("/actuator/prometheus");
    assert_eq!(status, 200, "{prom}");
    assert_eq!(
        sample(
            &prom,
            "autumn_cluster_frames_rejected_total{reason=\"sender\"}"
        ),
        Some(0.0),
        "{prom}"
    );
    assert_eq!(sample(&prom, "autumn_cluster_members"), Some(2.0), "{prom}");
}

#[test]
fn accept_any_iroh_peer_lets_a_stranger_in() {
    let dir = TempDir::new("cluster");
    let a = Member::new(dir.path(), "alpha");
    let c = Member::new(dir.path(), "gamma");
    let sa = start(
        &dir,
        &a,
        &[],
        &[("AUTUMN_CLUSTER__ACCEPT_ANY_IROH_PEER", "true")],
    );
    let sc = start(&dir, &c, &[&a], &[]);
    eventually("gamma joins alpha", DEADLINE, || {
        sa.sees("gamma") && sc.sees("alpha")
    });
    assert!(!sa.log_text().contains(REFUSED));
}

/// Boundary: with no seeds and no opt-in, a node refuses every joiner.
#[test]
fn a_node_with_no_seeds_refuses_every_joiner() {
    let dir = TempDir::new("cluster");
    let a = Member::new(dir.path(), "alpha");
    let c = Member::new(dir.path(), "gamma");
    let sa = start(&dir, &a, &[], &[]);
    let _sc = start(&dir, &c, &[&a], &[]);
    eventually("the refusal", DEADLINE, || sa.log_text().contains(REFUSED));
    assert!(!within(Duration::from_secs(2), || sa.sees("gamma")));
}

/// Finding: `[iroh] allowed_peers` replaces known-peer admission for the
/// cluster too (`iroh_transport.rs:247-273`). A member that lists only an
/// operator never forms the cluster, and it logs no refusal.
#[test]
fn allowed_peers_replace_known_peer_admission() {
    let dir = TempDir::new("cluster");
    let a = Member::new(dir.path(), "alpha");
    let b = Member::new(dir.path(), "beta");
    let operator = Member::new(dir.path(), "operator");
    let only_operator = [("AUTUMN_IROH__ALLOWED_PEERS", operator.id.as_str())];
    let sa = start(&dir, &a, &[&b], &only_operator);
    let sb = start(&dir, &b, &[&a], &only_operator);
    assert!(!within(Duration::from_secs(5), || sa.sees("beta")
        || sb.sees("alpha")));
    assert!(!sa.log_text().contains(REFUSED));
    assert!(!sb.log_text().contains(REFUSED));
}

/// Boundary: when `allowed_peers` also lists the other member, the cluster forms.
#[test]
fn allowed_peers_that_list_the_members_form_the_cluster() {
    let dir = TempDir::new("cluster");
    let a = Member::new(dir.path(), "alpha");
    let b = Member::new(dir.path(), "beta");
    let operator = Member::new(dir.path(), "operator");
    let for_a = format!("{},{}", operator.id, b.id);
    let for_b = format!("{},{}", operator.id, a.id);
    let sa = start(&dir, &a, &[&b], &[("AUTUMN_IROH__ALLOWED_PEERS", &for_a)]);
    let sb = start(&dir, &b, &[&a], &[("AUTUMN_IROH__ALLOWED_PEERS", &for_b)]);
    eventually("two members on each side", DEADLINE, || {
        sa.sees("beta") && sb.sees("alpha")
    });
}
