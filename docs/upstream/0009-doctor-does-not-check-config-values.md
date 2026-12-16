# Upstream issue draft: `autumn doctor` does not check config values

Target: Autumn 0.12.0 (`autumn-cli`). Watershed finding F-15 (Claim).

## What happens

`src/doctor/local_checks.rs:40-92` checks TOML syntax and key names only.
With `key_exchange = "classical"` in `autumn.toml`, doctor passes and the
app exits 1 at boot. Draft 0002 shows the env case.

## How to see it

Watershed check: `ridealong.finding_doctor_passes_bad_key_exchange`.

## Expected

Doctor fails on a value that boot refuses, as it does for the iroh relay.
