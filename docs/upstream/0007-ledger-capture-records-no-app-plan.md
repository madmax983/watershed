# Upstream issue draft: Ledger capture records no plan for app statements

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-11 (Claim)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`crates/autumn-web/src/ledger_capture.rs:62` sets `WORKSPACE_ROOT` to
`CARGO_MANIFEST_DIR/../..`. For an app that uses autumn-web from
crates.io, that is the cargo registry source directory, not the app.
`resolve_site` (`:406`) keeps only frames under that root (`:414-416`),
so a frame in the app's own code is never a candidate. App statements are
never attributed to app code.

What the capture then writes is read from the source only. Watershed did
not run it. The registry root also holds diesel, tokio and autumn-web. With
debug info for dependencies (the default dev profile), the innermost
non-plumbing frame can be a registry frame, for example in diesel.
`is_test_code` (`:457-471`) passes it, because its path contains
`src/`. So the site is a registry frame or none. With none, `record()`
returns early (`:350`). In both cases, no full-scan, auto-index or sort
finding points at the app's code.

The module doc (`:1-7`, `:16-17`) describes Autumn's own CI and a
"workspace `src/` file". The 0.12.0 changelog entry ("the Ledger capture
plans SQLite statements", `CHANGELOG.md:159-164`) does not limit capture
to Autumn's own repository.

## How to see it

Watershed check: `ridealong.ledger_capture_plan_record`
([tools/drill/ridealong.py](https://github.com/madmax983/watershed/blob/main/tools/drill/ridealong.py)). It is a SKIP:
it gives this reason and does not run the capture. Watershed runs
`EXPLAIN QUERY PLAN` itself (`ridealong.ledger_eqp_gate`, same file).

## On main

Checked on main at ba14b1f: `ledger_capture.rs` is the same as in
0.12.0, so app frames are still never under `WORKSPACE_ROOT`. CHANGELOG
Unreleased has no fix.

## Expected

Capture finds the app's frames when autumn-web comes from a registry, or
the changelog says that capture works only in Autumn's own repository.
