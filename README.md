# Watershed

Watershed is a demo of Autumn 0.12.0. It runs one river basin on one Linux
machine: six gauging stations, a standby and a confluence. Seven acts show
each `### Added` entry of the 0.12.0 changelog, with one failure each and the
check that sees it. [`PITCH.md`](PITCH.md) maps all 62 entries to checks.
[`FINDINGS.md`](FINDINGS.md) lists where Autumn differs from its changelog.

## Start the basin

```bash
tools/basin.sh
```

The script builds the station and the confluence, then starts the
confluence. `cargo run -p watershed-confluence` alone does not build the
station binary. The drill starts its basin with this command (R1). Open
<http://localhost:3000/console>. The confluence starts every station,
the standby and (on request) a stranger. The console controls are rain, kill,
freeze, thaw, restart, flood, takeover, giveback and the stranger.

## How it fits

```mermaid
flowchart LR
  subgraph basin["Basin: iroh cluster, relay disabled"]
    alder --> cedar
    birch --> cedar
    cedar --> elm
    dunlin --> elm
    elm --> fen
    standby
  end
  stranger -. refused .-> basin
  confluence["confluence: console, supervisor, origin"] -- checked wire client over iroh --> basin
  confluence -- signed publish --> edge["edge host: capsule"]
  reader --> edge
  edge -- fall-through --> confluence
```

- A station has no TCP port. It serves HTTP on a Unix socket and to peers
  over iroh (ADR-0001).
- The confluence is the only caller with `#[contract_checked]` reads
  (ADR-0002).
- Readings live in two fleets: SQLite, and a log-mode `hydro` fleet
  (ADR-0005).
- The station page runs at the edge and at the origin from one source
  (ADR-0004).

The NAT failure in Act 2 is a stand-in. It uses the TCP transport with an
advertise address that nothing can dial. Real NAT, relays and address lookup
are not tested.

## Crates

| Crate | Role |
|---|---|
| `basin` | Pure models: river, flow, total, admission, coverage, PITCH parser. |
| `watershed-ui` | Markup, view models and fixtures. No `autumn-web` dependency. |
| `watershed-station` | One station: iroh, cluster, fleets, sketches, canary faults. |
| `watershed-confluence` | Console, supervisor, origin, edge KV, coverage, sketch merge. |
| `watershed-estuary` | The edge pages and the capsule binary. |
| `watershed-headwaters` | Act 1: schema.org pages and the story gallery. |
| `watershed-gauge-reader` | Act 7: the `calibrate_gauge` MCP tool. |
| `watershed-ridealong` | Devtools, Ledger EQP, HTTP/3, PQ TLS, SNS, `TenantId`. |
| `verus/` | Verus models V-1 to V-3 (CI runs them). |

## Verify

```bash
./verify.sh
```

```bash
./verify.sh --quick
```

`verify.sh` runs eight steps: lints and the tool self-tests, tests and
coverage, the Ledger lane, the capsule build and lane test, the contract
sweep, the drill, the Durable Object stage and the PITCH matrix over both
drill runs, then the routes audit and Verus. `--quick` skips the drill, the
Durable Object stage and the matrix. A skipped step prints `SKIP` and its
reason. A drill step where some checks skipped prints `PART` and names them.
In CI, a skip of the R14 check is a failure.

The drill alone:

```bash
python3 -m tools.drill
```

```bash
python3 -m tools.drill --stage act2
```

It writes `target/drill/results.json` (or the file that `--out` names). Its
last check fails if a check that `PITCH.md` names is not registered, or did
not pass. `python3 -m tools.drill --merge A.json B.json` judges the matrix
over two partial runs.

## What it needs

- Rust 1.97 with the `wasm32-wasip1` target.
- The `autumn` CLI 0.12.0 with the `iroh` feature.
- Node 22 for the Durable Object stage.
- PostgreSQL 16 server binaries for `experiments srm`.
- `openssl` for the TLS tests.

Nothing in a default run contacts a third-party host (R14).
