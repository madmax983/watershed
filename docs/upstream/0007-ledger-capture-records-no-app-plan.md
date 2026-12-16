# Upstream issue draft: Ledger capture records no plan for app statements

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-11 (Claim).

## What happens

`src/ledger_capture.rs:62` sets the workspace root from autumn-web's own
manifest directory. For an app that uses autumn-web from crates.io, that
is the cargo registry. `resolve_site` (`:406`) then finds no app frame,
and `record()` returns early (`:350`). An app statement gets no plan
record, so no full-scan, auto-index or sort finding.

## How to see it

Watershed check: `ridealong.ledger_capture_plan_record` (it skips with
this reason). Watershed runs `EXPLAIN QUERY PLAN` itself
(`ridealong.ledger_eqp_gate`).

## Expected

Capture finds the app's frames when autumn-web comes from a registry, or
the changelog says that capture works only in Autumn's own repository.
