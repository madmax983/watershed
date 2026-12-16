# Upstream issue draft: framework scripts need the `htmx` feature

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-28 (Claim).

## What happens

Without autumn-web's `htmx` feature, `/static/js/htmx.min.js` is 404
(`src/framework_scripts.rs:14-27`). The changelog entry for the
autumn-ui scripts does not name the feature.

## How to see it

Watershed turns on `htmx` in the workspace. Test:
`crates/watershed-headwaters/tests/act1/assets.rs`,
`the_served_scripts_are_the_autumn_ui_bytes`.

## Expected

The changelog names the feature, or the scripts are served without it.
