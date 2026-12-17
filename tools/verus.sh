#!/usr/bin/env bash
# Verify the three Verus models. Exit 0 when all verify.
set -euo pipefail
cd "$(dirname "$0")/.."
VERUS="${VERUS:-verus}"
if ! command -v "$VERUS" >/dev/null 2>&1; then
    echo "verus: not installed" >&2
    exit 127
fi
"$VERUS" --crate-type=lib verus/src/lib.rs
