# Upstream issue draft: a misspelt `key_exchange` env value fails open

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-14
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`AUTUMN_SERVER__TLS__KEY_EXCHANGE=post-quantum-only` (a hyphen) is not a
valid value. `crates/autumn-web/src/config/env_overrides.rs:161-167`
prints "is not valid, ignoring" to stderr and keeps the default, `hybrid`.
The call site is `crates/autumn-web/src/config/load.rs:2121-2125`. The
server then accepts a classical-only client. The same value in
`autumn.toml` stops boot: serde rejects the unknown variant
(`crates/autumn-web/src/config/tls.rs:199-200`).

`autumn doctor` passes in both cases, because it does not check values
(`crates/autumn-cli/src/doctor/local_checks.rs:40-96`, finding F-15).

## How to see it

Watershed checks: `ridealong.finding_env_key_exchange_fails_open` and
`ridealong.finding_doctor_passes_bad_key_exchange`
([tools/drill/ridealong.py](https://github.com/madmax983/watershed/blob/main/tools/drill/ridealong.py)).

## On main

Checked on main at ba14b1f: `parse_env` (`env_overrides.rs:161-167`) and
the TLS env block (`load.rs:2097-2126`) are the same as in 0.12.0.
CHANGELOG Unreleased has no fix.

## Expected

An invalid security setting from the environment stops boot, as the same
setting from `autumn.toml` does.
