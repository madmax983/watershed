# Upstream issue draft: the catalogue check reports JSON-LD as an inline script

Target: Autumn 0.12.0 (`autumn-ui`). Watershed finding F-1 (Claim).

## What happens

`check::catalogue` reports `<script type="application/ld+json">` as
`Problem::InlineScript`. JSON-LD is data. The browser does not run it. A
page with structured data cannot pass the check.

## How to see it

Watershed test: `crates/watershed-ui/tests/catalogue.rs`,
`finding_json_ld_block_fails_the_check`.

## Expected

The check ignores a script of type `application/ld+json`, or the
changelog says that JSON-LD fails the check.
