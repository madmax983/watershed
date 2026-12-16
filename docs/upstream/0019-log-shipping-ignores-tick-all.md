# Upstream issue draft: log and generation shipping ignore `tick_all`

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-33 (Claim).

## What happens

`ShipMode::Log` and `Generations` ship on a per-database timer with a
random first phase (`src/db/fleet/generations.rs:1819-1837`). `tick_all`
does not ship them.

## How to see it

Watershed tests call `ship_now`
(`crates/watershed-station/tests/hydro.rs`).

## Expected

`tick_all` ships every mode, or the docs say which modes it skips.
