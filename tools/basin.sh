#!/usr/bin/env bash
# basin.sh: build the station and the confluence, then start the basin.
# Usage: tools/basin.sh
# `cargo run -p watershed-confluence` alone does not build the station
# binary, and the confluence needs it. This script builds both, then starts
# the confluence with the station binary of the same build.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cargo build --manifest-path "$root/Cargo.toml" -p watershed-station -p watershed-confluence
target="$(cargo metadata --manifest-path "$root/Cargo.toml" --format-version 1 --no-deps |
  sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
export WATERSHED_STATION_BIN="$target/debug/watershed-station"
exec "$target/debug/watershed-confluence" "$@"
