# CLAUDE.md

Watershed demonstrates Autumn 0.12.0. Read `README.md`, `PITCH.md` and
`docs/PLAN.md` first.

## Rules

- Method: spec, proof, failing test, code, refactor. A model change starts in
  `verus/src/` and `crates/basin`.
- No behaviour without a test. Real-process tests start real binaries and
  mock nothing.
- Waits poll with a deadline. Never sleep a fixed time.
- No `unwrap()` in production code. `thiserror` in libraries, `anyhow` in
  binaries. Newtypes for ids.
- Docs and comments are short and use ASD-STE100 style.
- A test that starts a process kills it on drop.
- When Autumn differs from its changelog, add a `FINDINGS.md` entry with
  evidence.
- A changelog entry with no check gets a waiver in `PITCH.md`. A waiver is
  not a pass.

## Commands

```bash
cargo fmt --all
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

```bash
python3 -m tools.drill --stage act2
```

```bash
python3 -m unittest discover -s tools/tests -t .
```

```bash
./verify.sh --quick
```

```bash
tools/basin.sh
```

```bash
cargo xtask fly-console
```

`tools/basin.sh` starts the basin (R1). `./verify.sh` with no flag also runs
the drill (step 6), the Durable Object stage and the PITCH matrix over both
drill runs (step 7, R11).

## Traps

- `cargo build -p watershed-station --features canary` replaces
  `target/debug/watershed-station`. Build it again without the feature
  before a basin test. The drill builds the canary as the `release_station`
  example instead.
- The workspace build fails with `--features canary` on purpose: the
  confluence reads `stage_cm` (Act 6).
- `[iroh] allowed_peers` replaces cluster admission. Every member lists every
  member (F-3).
- `AUTUMN_LOG__FORMAT` takes `Json`, not `json` (F-9).
- Do not run the confluence binary from a crate directory. It writes its run
  directory (`.watershed/`) in the working directory.
- Verus does not run locally here. CI runs it with a pinned release
  (`tools/verus.sh`).
