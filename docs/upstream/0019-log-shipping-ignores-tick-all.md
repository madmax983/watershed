# Upstream issue draft: log and generation shipping ignore `tick_all`

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding
[F-33](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).

## What happens

`ShipMode::Log` and `Generations` ship on a per-database timer with a
random first phase (`GenerationShipper::on_open`,
`crates/autumn-web/src/db/fleet/generations.rs:1827-1852`).
`FleetReplication::tick_all`
(`crates/autumn-web/src/db/fleet_replication.rs:1503-1512`) ticks only the
replicas in its own registry, so it does not ship them.

## How to see it

Watershed tests call `ship_now`
([`crates/watershed-station/tests/hydro.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-station/tests/hydro.rs)).

## On main

Checked on main at ba14b1f: the timer is at `generations.rs:1836-1861`
(random phase at `:1836-1839`, timer loop at `:1846-1860`). It moved 9
lines because a `fenced` helper was added at `:1485`. `fleet_replication.rs`
is the same as in 0.12.0, and CHANGELOG `[Unreleased]` has no fix.

## Expected

`tick_all` ships every mode, or the docs say which modes it skips.
