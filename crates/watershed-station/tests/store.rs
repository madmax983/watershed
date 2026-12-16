//! Readings in two fleets, and their coverage (entry 28, I-7, model V-1).
//!
//! A "kill" here is a lost volume: a second store on a new volume restores
//! from the replica, and the first never ships again. The proptest runs the
//! same schedule on `basin::coverage::World` and on real fleets, and checks
//! that both give the same coverage for every reading.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use autumn_web::db::fleet::DatabaseFleet;
use autumn_web::db::fleet_replication::FleetReplication;
use autumn_web::fleet_layout::{FleetMode, ReplicaKeyTemplate};
use autumn_web::lock::FencingToken;
use autumn_web::time::{ClockSource, TickingClock, Timestamp};
use basin::coverage::{Commit, Coverage, World};
use basin::ids::StationSlug;
use proptest::prelude::*;
use watershed_station::hydro::{HYDRO_REPLICA_KEY, HydroEngine, hydro_config, hydro_name};
use watershed_station::store::{NewReading, ReadingStore, StoredReading, from_fleet};

struct Volume {
    store: ReadingStore,
    readings: Arc<FleetReplication>,
    _hydro: Arc<FleetReplication>,
}

impl Volume {
    /// One pass of the readings replicator, and one ship of the hydro
    /// log. A log-mode fleet ships on its own timer, not on a tick.
    async fn tick(&self) {
        common::tick(&self.readings).await;
        let hydro = self.store.hydro_fleet();
        let key = hydro.key_for("alder").expect("key");
        hydro.ship_now(&key).await.expect("ship the hydro log");
    }
}

fn clock() -> Arc<TickingClock> {
    Arc::new(TickingClock::starting_at(
        Timestamp::from_second(1_700_000_000).expect("time"),
    ))
}

fn step(clock: &TickingClock) {
    clock.advance(Duration::from_millis(1));
}

async fn volume(dir: &Path, name: &str, restore: bool, clock: &Arc<TickingClock>) -> Volume {
    let on_clock = || Arc::clone(clock) as Arc<dyn ClockSource>;
    let config = common::config(&dir.join(name).join("fleet"), restore);
    let (readings, rr) = common::replicated(
        DatabaseFleet::builder(config.clone())
            .build()
            .expect("fleet"),
        common::replication(dir, restore, on_clock()),
    );
    let hydro_fleet = DatabaseFleet::with_engine(
        &hydro_config(&config, &dir.join(name).join("hydro")),
        HydroEngine::default(),
    )
    .expect("hydro fleet")
    .named(hydro_name().expect("hydro is a fleet name"))
    .expect("name");
    let (hydro, hr) = common::replicated(
        hydro_fleet,
        common::replication_at(dir, "alder/dev/fleets/hydro", restore, on_clock())
            .with_replica_key(
                ReplicaKeyTemplate::parse(HYDRO_REPLICA_KEY, FleetMode::Tenant).expect("tpl"),
            )
            .expect("fits"),
    );
    let store = ReadingStore::new(
        StationSlug::new("alder").expect("slug"),
        readings,
        hydro,
        on_clock(),
        &format!("{name}x"),
    )
    .expect("store");
    store.prepare().await.expect("prepare opens both databases");
    // A commit at the instant of the open can be of an earlier file.
    step(clock);
    Volume {
        store,
        readings: rr,
        _hydro: hr,
    }
}

fn level(n: u32) -> NewReading {
    NewReading {
        stage_cm: 40 + n,
        discharge_lps: 10 * n,
        at_ms: 1_000 + u64::from(n),
    }
}

async fn commit(v: &Volume, clock: &TickingClock, n: u32) -> StoredReading {
    let r = v.store.commit(level(n)).await.expect("commit");
    step(clock);
    r
}

/// Entry 28: Pending before a tick, Covered after it.
#[tokio::test]
async fn a_commit_is_pending_then_covered() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let a = volume(tmp.path(), "a", false, &clock).await;
    a.tick().await;
    let r = commit(&a, &clock, 1).await;
    assert_eq!(a.store.coverage(&r), Coverage::Pending);
    a.tick().await;
    assert_eq!(a.store.coverage(&r), Coverage::Covered);
    let rows = a.store.readings().await.expect("rows");
    assert_eq!(rows, std::slice::from_ref(&r));
    let samples = a.store.samples().await.expect("samples");
    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].id, r.id, "the hydro fleet has the same reading");
}

/// Each row is judged by the bound at the time of its judgement, not by a
/// bound read before it. A later tick covers a row that an earlier bound
/// leaves pending. A bound read after the judgement covers it too, so the
/// coverage report reads its bounds last.
#[tokio::test]
async fn a_row_is_judged_by_the_bound_of_the_moment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let a = volume(tmp.path(), "a", false, &clock).await;
    a.tick().await;
    let r = commit(&a, &clock, 1).await;
    let early = a.store.bound().expect("a tick proved a bound");
    a.tick().await;
    assert_eq!(a.store.coverage(&r), Coverage::Covered);
    let at =
        Timestamp::from_nanosecond(i128::from(r.committed_at_ns.expect("time"))).expect("time");
    let epoch = i64::try_from(r.epoch)
        .ok()
        .and_then(|e| FencingToken::try_from(e).ok());
    assert_eq!(
        from_fleet(early.coverage(at, epoch)),
        Coverage::Pending,
        "the early bound does not judge the row"
    );
    let late = a.store.bound().expect("bound");
    assert_eq!(from_fleet(late.coverage(at, epoch)), Coverage::Covered);
    assert!(late.through() >= early.through(), "a bound only grows");
}

/// Boundary: before the first tick there is no bound. A reading of this
/// process is then Pending, never Covered.
#[tokio::test]
async fn with_no_bound_a_reading_is_not_covered() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let a = volume(tmp.path(), "a", false, &clock).await;
    let r = commit(&a, &clock, 1).await;
    assert!(a.store.bound().is_none());
    assert_eq!(a.store.coverage(&r), Coverage::Pending);
    let mut old = r;
    old.committed_at_ns = None;
    assert_eq!(a.store.coverage(&old), Coverage::Stale, "no time, no proof");
}

/// I-7 on one schedule: a kill keeps every Covered reading, loses the
/// Pending ones, and old readings report Stale on the new file.
#[tokio::test]
async fn a_kill_keeps_every_covered_reading() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let a = volume(tmp.path(), "a", false, &clock).await;
    a.tick().await;
    let mut covered = Vec::new();
    for n in 1..=3 {
        covered.push(commit(&a, &clock, n).await);
    }
    a.tick().await;
    let pending = commit(&a, &clock, 4).await;
    assert!(
        covered
            .iter()
            .all(|r| a.store.coverage(r) == Coverage::Covered)
    );
    assert_eq!(a.store.coverage(&pending), Coverage::Pending);

    let b = volume(tmp.path(), "b", true, &clock).await;
    b.tick().await;
    let rows = b.store.readings().await.expect("rows");
    assert_eq!(rows, covered, "every Covered reading, and nothing else");
    let samples: Vec<_> = b.store.samples().await.expect("samples");
    assert_eq!(
        samples.iter().map(|s| s.id.clone()).collect::<Vec<_>>(),
        covered.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        "the hydro journal agrees"
    );
    for r in &covered {
        assert_eq!(b.store.coverage(r), Coverage::Stale, "older than the file");
    }
    let fresh = commit(&b, &clock, 5).await;
    assert_ne!(fresh.id, pending.id, "a lost id is never used again");
    assert_eq!(b.store.coverage(&fresh), Coverage::Pending);
    b.tick().await;
    assert_eq!(b.store.coverage(&fresh), Coverage::Covered);
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Commit,
    Ship,
    Kill,
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![4 => Just(Op::Commit), 2 => Just(Op::Ship), 1 => Just(Op::Kill)]
}

async fn run_schedule(ops: Vec<Op>) -> Result<(), TestCaseError> {
    let tmp = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let mut world = World::default();
    let mut vol = volume(tmp.path(), "v0", false, &clock).await;
    vol.tick().await;
    let mut made: BTreeMap<Commit, StoredReading> = BTreeMap::new();
    // What the volume holds from earlier files: the model's replica covers
    // only the current file.
    let mut base: BTreeSet<Commit> = BTreeSet::new();
    let mut volumes = 0;
    for op in ops {
        match op {
            Op::Commit => {
                let c = world.commit();
                made.insert(
                    c,
                    commit(&vol, &clock, u32::try_from(c.t).unwrap_or(0)).await,
                );
            }
            Op::Ship => {
                prop_assert!(world.ship(world.now()));
                vol.tick().await;
                step(&clock);
            }
            Op::Kill => {
                base.extend(world.rewind());
                volumes += 1;
                vol = volume(tmp.path(), &format!("v{volumes}"), true, &clock).await;
                vol.tick().await;
                step(&clock);
                let rows = vol.store.readings().await.expect("rows");
                let want: Vec<&StoredReading> = base.iter().filter_map(|c| made.get(c)).collect();
                prop_assert_eq!(
                    rows.iter().collect::<Vec<_>>(),
                    want,
                    "the restore is the replica"
                );
            }
        }
        for (c, r) in &made {
            prop_assert_eq!(vol.store.coverage(r), world.coverage(*c), "commit {:?}", c);
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// The framework's answer equals the model's on every schedule.
    #[test]
    fn the_framework_follows_the_coverage_model(ops in proptest::collection::vec(arb_op(), 1..14)) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(run_schedule(ops))?;
    }
}
