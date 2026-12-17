# Upstream issue draft: `autumn dev --ui` builds the UI crate with no features

Target: Autumn 0.12.0 (`autumn-cli`). Watershed finding
[F-31](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).

## What happens

`crates/autumn-cli/src/dev.rs:1356-1366` runs `cargo build -p <ui_package>`
with no `--features`. The UI preview build calls it through
`cargo_build_capturing` (`crates/autumn-cli/src/dev/ui.rs:321-323`,
`dev.rs:1479-1482`). `[dev]` has no features key (`DevConfig`,
`dev.rs:60-73`). A preview binary behind a feature cannot run.
`docs/guide/ui-preview.md` does not say so.

## How to see it

Watershed check:
[`act1.dev_ui_serves_the_preview`](https://github.com/madmax983/watershed/blob/main/tools/drill/act1_headwaters.py).
[`watershed-ui`](https://github.com/madmax983/watershed/blob/main/crates/watershed-ui/Cargo.toml) uses a native-only
dependency instead of a feature.

## On main

Checked on main at ba14b1f: `dev.rs:1356-1366`, `dev.rs:60-73` and
`dev/ui.rs:321-323` are the same as in 0.12.0. CHANGELOG `[Unreleased]` has
no fix.

## Expected

A `[dev] ui_features` setting, or a doc line that the preview binary must
build with default features.
