# Upstream issue draft: an empty `AUTUMN_CLUSTER__SEED_PEERS` becomes one blank seed

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding
[F-27](https://github.com/madmax983/watershed/blob/main/FINDINGS.md) (Bug).

## What happens

`parse_env_csv` (`crates/autumn-web/src/config/env_overrides.rs:258-262`,
called from `crates/autumn-web/src/config/load.rs:1503-1507`) turns `""` into
`[""]`. Boot on iroh then fails with `cluster.seed_peers[0] is ""`.
`AUTUMN_IROH__ALLOWED_PEERS` uses `parse_env_csv_non_empty`
(`load.rs:1558-1562`) and does not have this problem. The doc comment of
`parse_env_csv_non_empty` (`env_overrides.rs:264-279`) gives the reason: a CI
or compose template writes `KEY=` for a value that is not filled in yet, so
`KEY=` clears the list. It also says that only `AUTUMN_DEPLOY__HOSTS` uses it
and the other CSV keys keep the old behaviour. But `AUTUMN_SHADOW__ROUTES`,
`AUTUMN_IROH__RELAY_URLS` and `AUTUMN_IROH__ALLOWED_PEERS` use it too.

The plain `parse_env_csv` also reads 11 other list keys, for example
`AUTUMN_CORS__ALLOWED_ORIGINS`, `AUTUMN_SECURITY__TRUSTED_HOSTS__HOSTS`,
`AUTUMN_SECURITY__TRUSTED_PROXIES__RANGES` and
`AUTUMN_TENANCY__PUBLIC_PATHS`. An empty value gives one blank entry for each.

## How to see it

Watershed test:
[`crates/watershed-station/tests/iroh_cluster/config.rs`](https://github.com/madmax983/watershed/blob/main/crates/watershed-station/tests/iroh_cluster/config.rs),
`an_empty_env_seed_list_is_one_blank_seed`.

## On main

Checked on main at ba14b1f: `env_overrides.rs:258-262` and
`load.rs:1503-1507` are the same as in 0.12.0. CHANGELOG `[Unreleased]` has
no fix.

## Expected

An empty value gives an empty list, as for `ALLOWED_PEERS`, for every CSV
list key.
