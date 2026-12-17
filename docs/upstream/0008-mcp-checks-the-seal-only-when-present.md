# Upstream issue draft: MCP checks the sealed state only when the client sends one

Target: Autumn 0.12.0 (`autumn-web`). Watershed finding F-12 (Bug).

## What happens

`RetryInput::into_input` (`src/mcp.rs:2877-2891`) opens the seal only if
`requestState` is present. An input response with no state goes to the
handler with `state = None`. A client can skip round one and send its
own answers. Each tool must refuse a missing state itself.

## How to see it

Watershed test:
`crates/watershed-gauge-reader/tests/gauge_reader/calibrate.rs`,
`answers_without_a_sealed_state_start_round_one_again`. The tool does the
check that the framework does not.

## Expected

A tool that returned `InputRequired` gets no input response without a
valid sealed state, or the docs say that each tool must check it.
