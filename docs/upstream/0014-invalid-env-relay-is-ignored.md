# Upstream issue draft: an invalid `AUTUMN_IROH__RELAY` is ignored with a stderr line only

Target: Autumn 0.12.0 (`autumn-web`, `autumn-cli`). Watershed finding
[F-26](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Bug).

## What happens

`AUTUMN_IROH__RELAY='n0,https://x.example'` is not valid.
`crates/autumn-web/src/config/load.rs:1541-1551` prints "is not valid,
ignoring" to stderr and keeps the TOML relay. The app boots. `autumn doctor`
passes. The operator asked for one relay and gets another.

The same value in `autumn.toml` is a load error: the TOML reader calls the
same `read_iroh_relay` and fails at `iroh.relay`
(`crates/autumn-web/src/config/realtime.rs:667`, `:830`). The doctor copies
the runtime behaviour on purpose: it applies the env overrides as boot does
(`iroh_relay_mode`, `crates/autumn-cli/src/doctor/http3_iroh.rs:488-507`).
A doctor test asserts that `AUTUMN_IROH__RELAY=bogus` keeps the TOML relay
(`crates/autumn-cli/src/doctor/tests.rs:2016-2023`).

Each typed `parse_env*` override warns and ignores an invalid value, for
example `parse_env`
(`crates/autumn-web/src/config/env_overrides.rs:161-168`). So this issue
asks for a policy change: an invalid env value fails. At least for
`AUTUMN_IROH__RELAY`, where TOML already fails on the same value.

## How to see it

Watershed test:
[`crates/watershed-station/tests/iroh_cluster/config.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-station/tests/iroh_cluster/config.rs),
`an_invalid_env_relay_is_ignored`.

Watershed check: [`iroh.doctor_reports_iroh_and_cluster_risks`](https://github.com/madmax983/watershed/blob/main/tools/drill/iroh_config.py)
(the "invalid env relay" case).

## On main

Checked on main at ba14b1f: `crates/autumn-web/src/config/load.rs:1541-1551`
and `crates/autumn-cli/src/doctor/tests.rs:2016-2023` are the same as in
0.12.0. CHANGELOG `[Unreleased]` has no fix.

## Expected

An invalid relay from the environment stops boot, as the same value in
`autumn.toml` does, and doctor fails on it.
