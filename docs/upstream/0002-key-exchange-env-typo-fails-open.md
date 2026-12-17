# Upstream issue draft: a misspelt `key_exchange` env value fails open

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-14.

## What happens

`AUTUMN_SERVER__TLS__KEY_EXCHANGE=post-quantum-only` (a hyphen) is not a
valid value. `config/env_overrides.rs:161-167` prints "is not valid,
ignoring" to stderr and keeps the default, `hybrid`. The server then accepts
a classical-only client. The same value in `autumn.toml` stops boot.

`autumn doctor` passes in both cases, because it does not check values
(`autumn-cli/src/doctor/local_checks.rs:40-92`, finding F-15).

## How to see it

Watershed checks: `ridealong.finding_env_key_exchange_fails_open` and
`ridealong.finding_doctor_passes_bad_key_exchange`.

## Expected

An invalid security setting from the environment stops boot, as the same
setting from `autumn.toml` does.
