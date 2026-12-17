# Upstream issue draft: `autumn doctor` does not check config values

Target: Autumn 0.12.0 (`autumn-cli`). Watershed finding F-15 (Claim)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`check_toml_content` (`crates/autumn-cli/src/doctor/local_checks.rs:40-96`)
checks TOML syntax and key names only. With `key_exchange = "classical"`
in `autumn.toml`, doctor passes and the app exits 1 at boot. Boot refuses
the value when serde reads it ("unknown variant",
`crates/autumn-web/src/config/tls.rs:199-200`). The `[server.tls]`
certificate check, `resolve_tls_doctor_data`
(`crates/autumn-cli/src/doctor/runtime_sources.rs:589-624`), reads only
`cert_path` and `key_path`. No doctor check reads `key_exchange`. Draft
0002 shows the env case.

## How to see it

Watershed check: `ridealong.finding_doctor_passes_bad_key_exchange`
([tools/drill/ridealong.py](https://github.com/madmax983/watershed/blob/main/tools/drill/ridealong.py)).

## On main

Checked on main at ba14b1f: `local_checks.rs` and `runtime_sources.rs`
are the same as in 0.12.0, and nothing in `crates/autumn-cli/src/doctor/`
reads `key_exchange`. CHANGELOG Unreleased has no fix.

## Expected

Doctor fails on a value that boot refuses, as it does for the iroh relay
(`crates/autumn-cli/src/doctor/http3_iroh.rs:210`).
