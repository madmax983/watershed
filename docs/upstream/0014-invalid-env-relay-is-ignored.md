# Upstream issue draft: an invalid `AUTUMN_IROH__RELAY` is ignored with a stderr line only

Target: Autumn 0.12.0 (`autumn-web`, `autumn-cli`). Watershed finding F-26 (Bug).

## What happens

`AUTUMN_IROH__RELAY='n0,https://x.example'` is not valid.
`src/config/load.rs:1541-1552` prints "is not valid, ignoring" to stderr
and keeps the TOML relay. The app boots. `autumn doctor` passes. The
operator asked for one relay and gets another.

## How to see it

Watershed test: `crates/watershed-station/tests/iroh_cluster/config.rs`,
`an_invalid_env_relay_is_ignored`. Check:
`iroh.doctor_reports_iroh_and_cluster_risks` (the "invalid env relay"
case).

## Expected

An invalid relay from the environment stops boot, as the same value in
`autumn.toml` does, and doctor fails on it.
