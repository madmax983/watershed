# Upstream issue draft: MCP checks the sealed state only when the client sends one

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-12 (Bug)
([FINDINGS.md](https://github.com/madmax983/watershed/blob/main/FINDINGS.md)).

## What happens

`RetryInput::into_input` (`crates/autumn-web/src/mcp.rs:2877-2897`)
opens the seal only if `requestState` is present (`:2883-2888`).
`RetryInput::read` (`:2851-2873`) accepts a missing or null
`requestState`. An input response with no state goes to the handler with
`state = None`. A client can skip round one and send its own answers.
Each tool must refuse a missing state itself.

The docs do not say this. The module doc
(`crates/autumn-web/src/mcp/input.rs:10-15`) says that a retry with a
"changed, foreign, stale or misplaced state is refused before the handler
runs". It does not cover a retry with no state. `McpInput::state`
(`input.rs:293-298`) says nothing about a missing state.

## How to see it

Watershed test:
[crates/watershed-gauge-reader/tests/gauge_reader/calibrate.rs](https://github.com/madmax983/watershed/blob/main/crates/watershed-gauge-reader/tests/gauge_reader/calibrate.rs),
`answers_without_a_sealed_state_start_round_one_again`. The tool does the
check that the framework does not.

## On main

Checked on main at ba14b1f: `mcp.rs` and `mcp/input.rs` are the same as
in 0.12.0, and the refs above still hold. CHANGELOG Unreleased has no fix.

## Expected

A tool that returned `InputRequired` gets no input response without a
valid sealed state, or the docs say that each tool must check it.
