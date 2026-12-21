#!/usr/bin/env bash
# verify.sh: the one gate. Nothing is done until this passes.
# Usage: ./verify.sh [--quick]
#   --quick skips step 6 (console and drill) and step 7 (Durable Object stage
#   and the PITCH matrix).
# A skipped step prints SKIP with its reason. It never prints PASS.
# A drill step where some checks skipped prints PART and names them.
set -uo pipefail

cd "$(dirname "$0")"
QUICK=0
[[ "${1:-}" == "--quick" ]] && QUICK=1
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"

declare -a RESULTS=()
FAILED=0
DRILL="$CARGO_TARGET_DIR/drill"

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

# have <program>: true when <program> is on PATH. `type -P` finds programs
# only, never a function of this script (such as verus).
have() { type -P "$1" >/dev/null 2>&1; }

# drill_step <number> <name> <results file> <command...>: a step that runs
# the drill. When checks skipped, PASS becomes PART with their names.
drill_step() {
  local n="$1" name="$2" file="$3"
  shift 3
  rm -f "$file"
  step "$n" "$name" "$@"
  [[ -f "$file" ]] || return 0
  local skipped
  skipped="$(python3 -m tools.drill --skipped "$file" | paste -sd, -)"
  if [[ -n "$skipped" ]]; then
    local last=$((${#RESULTS[@]} - 1))
    RESULTS[last]="${RESULTS[last]/#PASS /PART }; skipped: ${skipped//,/, }"
  fi
}

# passed_some: read cargo test output on stdin; true when a test ran and
# none failed. A name filter that matches no test is not a pass.
passed_some() {
  grep -Eq 'test result: ok\. [1-9][0-9]* passed'
}

lints() {
  cargo fmt --all --check &&
    cargo clippy --workspace --all-targets -- -D warnings
}

tool_tests() {
  python3 -m unittest discover -s tools/tests -t .
}

tests() {
  cargo test --workspace
}

coverage() {
  cargo llvm-cov -p basin --fail-under-lines 85
}

ledger() {
  local out
  out="$(cargo test -p watershed-ridealong --test ridealong ledger_eqp 2>&1)" || {
    echo "$out"
    return 1
  }
  echo "$out"
  passed_some <<<"$out"
}

edge_lanes() {
  (cd crates/watershed-estuary && autumn build --debug --edge) &&
    cargo test -p watershed-confluence --test lane
}

sweep() {
  python3 tools/contract_sweep.py "$@"
}

# CI must check R14: there a skip of the strace check is a failure.
drill() {
  python3 -m tools.drill --skip-stage act4do --out "$DRILL/results-main.json" \
    ${CI:+--require iroh.r14_no_third_party_host}
}

drill_do() {
  python3 -m tools.drill --stage act4do --out "$DRILL/results-act4do.json"
}

# R11: judge the PITCH matrix over both drill runs, in full.
matrix() {
  python3 -m tools.drill --merge "$DRILL/results-main.json" "$DRILL/results-act4do.json" \
    --out "$DRILL/results.json"
}

routes_audit() {
  (cd crates/watershed-station &&
    WATERSHED_ROLE=station WATERSHED_SLUG=alder autumn routes audit --bin watershed-station) &&
    (cd crates/watershed-estuary && autumn routes audit --bin estuary-origin) &&
    (cd crates/watershed-confluence &&
      WATERSHED_RUN_DIR="$(mktemp -d)" autumn routes audit) &&
    (cd crates/watershed-gauge-reader && autumn routes audit) &&
    (cd crates/watershed-headwaters && autumn routes audit)
}

verus() {
  tools/verus.sh
}

step 1 "fmt and clippy (pedantic, nursery)" lints
step 1 "tool self-tests" tool_tests
if have node; then
  step 1 "Cloudflare path routing" node --test xtask/src/cloudflare/routes.test.mjs
fi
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
if have autumn; then
  step 5 "contract sweep" sweep
else
  step 5 "contract sweep, build part" sweep --skip-release-check
  skip 5 "contract sweep, release part" "the autumn CLI is not installed"
fi
RAN_DRILL=0
if ((QUICK)); then
  skip 6 "console and drill" "--quick"
  skip 7 "Durable Object stage" "--quick"
else
  if have autumn; then
    drill_step 6 "console and drill" "$DRILL/results-main.json" drill
    RAN_DRILL=$((RAN_DRILL + 1))
  else
    skip 6 "console and drill" "the autumn CLI is not installed"
  fi
  if have node; then
    drill_step 7 "Durable Object stage" "$DRILL/results-act4do.json" drill_do
    RAN_DRILL=$((RAN_DRILL + 1))
  else
    skip 7 "Durable Object stage" "no Workers runtime (node) is installed"
  fi
fi
if ((RAN_DRILL == 2)); then
  step 7 "PITCH matrix over both drill runs (R11)" matrix
  # A waiver is not a pass: show the waived rows in the summary.
  waived="$(python3 -m tools.drill --waived | paste -sd, -)"
  if [[ -n "$waived" ]]; then
    last=$((${#RESULTS[@]} - 1))
    RESULTS[last]="${RESULTS[last]/#PASS /PART }; waived rows: ${waived//,/, }"
  fi
else
  skip 7 "PITCH matrix over both drill runs (R11)" "steps 6 and 7 did not both run"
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
