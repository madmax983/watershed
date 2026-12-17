# ADR-0005: The second fleet engine

- Status: accepted
- Date: 2026-12-16
- Decider: the Watershed maintainer

## Context

The changelog names a second fleet. Autumn 0.12.0 ships only
`SqliteEngine`. `ShipMode::Log` is open only to plugin engines.

## Decision

- Readings stay in the default SQLite fleet, one tenant per station.
- The time series uses a second fleet named `hydro`. Watershed writes its
  own `FleetEngine` for it, in log mode, with a templated replica key.
- Both fleets join one slot ownership, so a takeover moves both under one
  epoch.

## Consequences

- Watershed owns a small engine. Its tests copy the shape of Autumn's own
  journal engine test.
- A finding records that no second engine ships.
