# Upstream issue draft: the canary rollback flag drains every replica

Target: Autumn 0.12.0 (`autumn-web`, `autumn-cli`). Watershed finding F-47.

## What happens

`autumn canary verdict --rollback` writes `tmp/autumn-canary-rollback.json`
(a relative path). Every replica that runs in that directory arms the
rollback signal and drains, stable or canary:

- `src/app/shutdown.rs:229-236` arms `canary_rollback_signal` on every replica.
- `src/app/run.rs:805` calls `begin_shutdown` at start if the flag exists.

Neither checks `CanaryState::is_canary()`.

## How to see it

1. Start a stable replica (no `AUTUMN_CANARY`) and a canary replica in one
   directory.
2. Run `autumn canary verdict --baseline s.log --candidate c.log --errors --rollback`
   on a faulty candidate.
3. Both replicas exit 0.

Watershed check: `act6.rollback_flag_drains_any_replica_in_its_directory`.

## Expected

Only replicas in the canary cohort drain. A stable replica ignores the flag.
