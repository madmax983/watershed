# Upstream issue draft: the catalogue check reports JSON-LD as an inline script

Target: Autumn 0.12.0 (`autumn-ui`). Watershed finding F-1 (Claim)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`check::catalogue` reports `<script type="application/ld+json">` as
`Problem::InlineScript`. JSON-LD is data. The browser does not run it. A
page with structured data cannot pass the check.

`crates/autumn-ui/src/check.rs:264-274` counts a `<script>` as inline
when it has no `src` attribute and a non-empty body. It does not read the
`type` attribute. `Scan::problems` (`:218-220`) then reports
`Problem::InlineScript`.

Autumn's own JSON-LD builder emits this tag.
`autumn_web::json_ld::JsonLd` renders
`<script type="application/ld+json">` (`crates/autumn-web/src/json_ld.rs:187`),
and the 0.12.0 changelog says so (`CHANGELOG.md:126-127`). A page that
uses it fails the catalogue check.

## How to see it

Watershed test:
[crates/watershed-ui/tests/catalogue.rs](https://github.com/madmax983/watershed/blob/main/crates/watershed-ui/tests/catalogue.rs),
`finding_json_ld_block_fails_the_check`.

## On main

Checked on main at ba14b1f: `check.rs:264-274` still counts any script
with a body and no `src` as inline, whatever its `type`. `check.rs` and
`json_ld.rs` are the same as in 0.12.0. CHANGELOG Unreleased has no fix.

## Expected

The check ignores a script of type `application/ld+json`, or the
changelog says that JSON-LD fails the check.
