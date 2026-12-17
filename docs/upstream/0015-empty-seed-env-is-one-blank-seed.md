# Upstream issue draft: an empty `AUTUMN_CLUSTER__SEED_PEERS` becomes one blank seed

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-27 (Bug).

## What happens

`parse_env_csv` (`src/config/env_overrides.rs:257-261`, called from
`src/config/load.rs:1503`) turns `""` into `[""]`. Boot on iroh then
fails with `cluster.seed_peers[0] is ""`. `AUTUMN_IROH__ALLOWED_PEERS`
uses the non-empty parser and does not have this problem.

## How to see it

Watershed test: `crates/watershed-station/tests/iroh_cluster/config.rs`,
`an_empty_env_seed_list_is_one_blank_seed`.

## Expected

An empty value gives an empty list, as for `ALLOWED_PEERS`.
