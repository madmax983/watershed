# Upstream issue draft: the canary rollback flag drains every replica

Target: Autumn 0.12.0 (`autumn-web`, `autumn-cli`). Watershed finding F-47
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`autumn canary verdict --rollback` writes `tmp/autumn-canary-rollback.json`
(a relative path, `crates/autumn-web/src/canary.rs:40`). Every replica that
runs in that directory arms the rollback signal and drains, stable or
canary:

- `crates/autumn-web/src/app/shutdown.rs:232-238` arms `canary_rollback_signal`
  on every replica. The select arm is at `:265`.
- `crates/autumn-web/src/app/run.rs:805-812` calls `begin_shutdown` at start
  if the flag exists. This is outside the `is_canary()` branch at `:794`.

Neither checks `CanaryState::is_canary()`.

## How to see it

1. Start a stable replica (no `AUTUMN_CANARY`) and a canary replica in one
   directory.
2. Run `autumn canary verdict --baseline s.log --candidate c.log --errors --rollback`
   on a faulty candidate.
3. Both replicas exit 0.

Watershed check: `act6.rollback_flag_drains_any_replica_in_its_directory`
([tools/drill/act6_canary.py](https://github.com/madmax983/watershed/blob/main/tools/drill/act6_canary.py)).

## On main

Checked on main at ba14b1f: `app/shutdown.rs`, `app/run.rs` and
`crates/autumn-cli/src/canary.rs` are the same as in 0.12.0, so the refs
above still hold. CHANGELOG Unreleased has no fix.

## Expected

Only replicas in the canary cohort drain. A stable replica ignores the flag.
