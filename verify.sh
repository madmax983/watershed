#!/usr/bin/env bash
# verify.sh: the one gate. Nothing is done until this passes.
# Usage: ./verify.sh [--quick]
#   --quick skips step 6 (console and drill) and step 7 (Durable Object stage).
# A skipped step prints SKIP with its reason. It never prints PASS.
set -uo pipefail

cd "$(dirname "$0")"
QUICK=0
[[ "${1:-}" == "--quick" ]] && QUICK=1
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"

declare -a RESULTS=()
FAILED=0

step() { # step <number> <name> <command...>
  local n="$1" name="$2"
  shift 2
  echo "==> [$n] $name"
  if "$@"; then
    RESULTS+=("PASS  [$n] $name")
  else
    RESULTS+=("FAIL  [$n] $name")
    FAILED=1
  fi
}

skip() { # skip <number> <name> <reason>
  echo "==> [$1] $2: SKIP ($3)"
  RESULTS+=("SKIP  [$1] $2 ($3)")
}

have() { command -v "$1" >/dev/null 2>&1; }

lints() {
  cargo fmt --all --check &&
    cargo clippy --workspace --all-targets -- -D warnings
}

tests() {
  cargo test --workspace
}

coverage() {
  cargo llvm-cov -p basin --fail-under-lines 85
}

ledger() {
  cargo test -p watershed-ridealong --test ridealong ledger_eqp
}

edge_lanes() {
  (cd crates/watershed-estuary && autumn build --debug --edge) &&
    cargo test -p watershed-confluence --test lane
}

sweep() {
  python3 tools/contract_sweep.py
}

drill() {
  python3 -m tools.drill --skip-stage act4do
}

drill_do() {
  python3 -m tools.drill --stage act4do
}

routes_audit() {
  (cd crates/watershed-station &&
    WATERSHED_ROLE=station WATERSHED_SLUG=alder autumn routes audit --bin watershed-station) &&
    (cd crates/watershed-estuary && autumn routes audit --bin estuary-origin) &&
    (cd crates/watershed-confluence && autumn routes audit) &&
    (cd crates/watershed-gauge-reader && autumn routes audit) &&
    (cd crates/watershed-headwaters && autumn routes audit)
}

verus() {
  tools/verus.sh
}

step 1 "fmt and clippy (pedantic, nursery)" lints
step 2 "workspace tests" tests
if have cargo-llvm-cov; then
  step 2 "basin coverage >= 85%" coverage
else
  skip 2 "basin coverage >= 85%" "cargo-llvm-cov is not installed"
fi
step 3 "Ledger SQLite lane" ledger
if have autumn; then
  step 4 "autumn build, then lane conformance" edge_lanes
else
  skip 4 "autumn build, then lane conformance" "the autumn CLI is not installed"
fi
step 5 "contract sweep" sweep
if ((QUICK)); then
  skip 6 "console and drill" "--quick"
  skip 7 "Durable Object stage" "--quick"
else
  if have autumn; then
    step 6 "console and drill" drill
  else
    skip 6 "console and drill" "the autumn CLI is not installed"
  fi
  if have node; then
    step 7 "Durable Object stage" drill_do
  else
    skip 7 "Durable Object stage" "no Workers runtime (node) is installed"
  fi
fi
if have autumn; then
  step 8 "autumn routes audit" routes_audit
else
  skip 8 "autumn routes audit" "the autumn CLI is not installed"
fi
if have verus; then
  step 8 "Verus models V-1 to V-3" verus
else
  skip 8 "Verus models V-1 to V-3" "verus is not on PATH; CI runs it"
fi

echo
printf '%s\n' "${RESULTS[@]}"
exit "$FAILED"
