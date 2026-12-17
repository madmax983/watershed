# Upstream issue draft: framework scripts need the `htmx` feature

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding
[F-28](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Claim).
Low severity: documentation only.

## What happens

Without autumn-web's `htmx` feature, `/static/js/htmx.min.js` is 404
(`crates/autumn-web/src/framework_scripts.rs:14-28`). The changelog entry for
the autumn-ui scripts (`CHANGELOG.md:424-426`, "autumn-web serves the same
bytes from there, at the same paths") does not name the feature.

`htmx` is a default feature of autumn-web (`crates/autumn-web/Cargo.toml:21`).
So only a `default-features = false` build gets the 404. Watershed builds
that way ([`Cargo.toml`](https://github.com/madmax983/watershed/blob/main/Cargo.toml)).
The source comment at `framework_scripts.rs:11-13` already says that the
htmx scripts need the feature. The gap is only in the changelog and guide text.

## How to see it

Watershed turns on `htmx` in the workspace. Watershed test:
[`crates/watershed-headwaters/tests/act1/assets.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-headwaters/tests/act1/assets.rs),
`the_served_scripts_are_the_autumn_ui_bytes`.

## On main

Checked on main at ba14b1f: `framework_scripts.rs:14-28` and the doc
comment at `:11-13` are the same as in 0.12.0. CHANGELOG `[Unreleased]` has
no fix.

## Expected

The changelog and guide say that the htmx scripts need the `htmx` feature,
or the scripts are served without it.
