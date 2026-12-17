# Upstream issue draft: a refused iroh peer is not counted

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-2 (Claim)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

With `[iroh] allowed_peers` set (`serve_app` needs it), a refused peer
gives one DEBUG line, "iroh: peer is not on the allow-list; closing"
(`crates/autumn-web/src/iroh.rs:627`). The WARN line in
`note_refused` (`crates/autumn-web/src/cluster/transport/iroh_transport.rs:557-568`)
runs only on the known-peer path (`:257`, `:268`), which is used when
`allowed_peers` is empty. It logs the first and every 100th refusal. No
metric counts a refusal on either path. The changelog says "the node that
refuses logs a warning" (`CHANGELOG.md:205-206`, under 0.12.0).

## How to see it

Watershed check: `act2.stranger_is_refused_and_counted`
([tools/drill/act2_basin.py](https://github.com/madmax983/watershed/blob/main/tools/drill/act2_basin.py)). It counts
refusals from the DEBUG log, because no counter exists.

## On main

Checked on main at ba14b1f: `iroh.rs` and `iroh_transport.rs` are the
same as in 0.12.0, and all refs above still hold. CHANGELOG Unreleased has
no fix.

## Expected

A counter counts each refusal on both paths, and the allow-list path logs
at WARN with the same rate limit.
