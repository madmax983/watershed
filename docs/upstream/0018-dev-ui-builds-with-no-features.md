# Upstream issue draft: `autumn dev --ui` builds the UI crate with no features

Target: Autumn 0.12.0 (`autumn-cli`). Watershed finding F-31 (Claim).

## What happens

`src/dev.rs:1356-1366` runs `cargo build -p <ui_package>` with no
`--features`. A preview binary behind a feature cannot run.

## How to see it

Watershed check: `act1.dev_ui_serves_the_preview`. `watershed-ui` uses a
native-only dependency instead of a feature.

## Expected

A `[dev] ui_features` setting, or a doc line that the preview binary must
build with default features.
