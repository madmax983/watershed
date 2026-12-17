# Upstream issue draft: SQLite does not create the control database directory

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding
[F-38](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Bug).

## What happens

Boot fails with "unable to open database file" when the directory of the
control database does not exist. The error does not name the path.

`create_pool` (`crates/autumn-web/src/db.rs:2518-2534`) builds the pool from
the database URL. `sqlite_connection_setup` (`db.rs:2418-2425`) calls
`diesel::SqliteConnection::establish(url)` and does not create the parent
directory. Fleet paths do create theirs
(`crates/autumn-web/src/db/fleet.rs:1229`, `:3291`). `PoolError`
(`db.rs:1685-1705`) has no variant that names the path.

## How to see it

Watershed makes the directory itself
([`crates/watershed-confluence/src/plan.rs:169`](https://github.com/madmax983/watershed/blob/main/crates/watershed-confluence/src/plan.rs#L169)).
Watershed test:
[`crates/watershed-confluence/tests/plan.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-confluence/tests/plan.rs),
`a_station_has_two_fleets_replicated_to_the_run_dir`.

## On main

Checked on main at ba14b1f: `db.rs` is the same as in 0.12.0, and the
primary SQLite pool still opens the URL with no `create_dir_all`
(`db.rs:2425`). CHANGELOG `[Unreleased]` has no fix.

## Expected

Boot creates the directory, or the error names the missing path.
