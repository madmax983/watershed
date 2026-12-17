"""Run the drill.

`python3 -m tools.drill [--stage S] [--skip-stage S] [--require NAME] [--out FILE]
[--list] [--no-basin]` runs checks. `--merge FILE...` judges the PITCH
matrix over the results of earlier runs. `--skipped FILE` prints the checks
that skipped in a results file.

Writes `target/drill/results.json` (or `--out`). Exit 0 if no check failed,
1 otherwise. A skipped check is printed as SKIP with its reason.
"""

from __future__ import annotations

import argparse
import importlib
import json
import re
import pkgutil
import sys
import time
import traceback
from pathlib import Path

from . import core

STAGE_MODULES = sorted(
    m.name for m in pkgutil.iter_modules([str(Path(__file__).parent)])
    if m.name not in ("core", "__main__")
)
MATRIX = "matrix.pitch_checks_passed"


PITCH_CHECK = re.compile(r"check: `?([a-z0-9_]+\.[a-z0-9_]+)`?")
SUBSTITUTE = re.compile(r"- (\d+(?:, \d+)*):")


def load_checks() -> None:
    """Import each stage module, so that each check is in core.REGISTRY."""
    for name in STAGE_MODULES:
        importlib.import_module(f"tools.drill.{name}")


def pitch_checks() -> dict[str, list[int]]:
    """Each check that PITCH.md names, with its row numbers."""
    named: dict[str, list[int]] = {}
    for line in (core.ROOT / "PITCH.md").read_text().splitlines():
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) == 5 and cells[0].isdigit():
            found = PITCH_CHECK.search(cells[4])
            if found:
                named.setdefault(found.group(1), []).append(int(cells[0]))
    return named


def pitch_substitutes(text: str | None = None) -> list[int]:
    """The rows under "### Substitutes" in PITCH.md. Each one is a waiver."""
    if text is None:
        text = (core.ROOT / "PITCH.md").read_text()
    rows: list[int] = []
    inside = False
    for line in text.splitlines():
        if line.startswith("#"):
            inside = line.strip() == "### Substitutes"
            continue
        found = SUBSTITUTE.match(line) if inside else None
        if found:
            rows += [int(n) for n in found.group(1).split(", ")]
    return sorted(rows)


def waived_rows() -> list[int]:
    """The PITCH rows that name a check but count as waivers (substitutes)."""
    named = pitch_checks()
    return sorted(set(pitch_substitutes()) & {r for rs in named.values() for r in rs})


def matrix_result(results: list[core.Result], full: bool,
                  selected: set[str] | None = None) -> core.Result:
    """R11: every check that PITCH.md names ran and passed.

    A named check that no stage registers always fails. In a full run every
    named check is judged. In a partial run, the named checks in `selected`
    (or, with no `selected`, those that ran) are judged. A substitute row
    (PITCH.md "### Substitutes") is reported as waived, not as checked.
    """
    load_checks()
    registered = {c.name for c in core.REGISTRY}
    status = {r.name: r.status for r in results}
    named = pitch_checks()
    judged = set(named) if full else (selected if selected is not None else set(status))
    bad = [f"{name} (rows {rows}): {status.get(name, 'did not run')}"
           for name, rows in sorted(named.items())
           if (name in judged and status.get(name) != "pass")]
    bad += [f"{name} (rows {rows}): no stage registers this check"
            for name, rows in sorted(named.items()) if name not in registered]
    rows = sum(len(r) for r in named.values())
    if bad:
        return core.Result(MATRIX, "fail", "; ".join(bad))
    ran = sum(1 for n in named if n in status)
    waived = waived_rows()
    listed = f" ({', '.join(map(str, waived))})" if waived else ""
    return core.Result(MATRIX, "pass",
                       f"{rows} rows: {rows - len(waived)} checked, {len(waived)} waived{listed}; "
                       f"{ran} of {len(named)} named checks ran and passed")


def read_results(path: Path) -> list[core.Result]:
    return [core.Result(**{k: r[k] for k in ("name", "status", "detail", "seconds") if k in r})
            for r in json.loads(path.read_text())]


def merge_results(paths: list[Path]) -> list[core.Result]:
    """The check results of several runs, without their matrix rows."""
    return [r for p in paths for r in read_results(p) if r.name != MATRIX]


def require(results: list[core.Result], required: list[str]) -> list[core.Result]:
    """A skip of a check in `required` is a failure."""
    for r in results:
        if r.name in required and r.status == "skip":
            r.status = "fail"
            r.detail = f"a required check skipped: {r.detail}"
    return results


def skipped_names(path: Path) -> list[str]:
    """The checks that skipped in a results file."""
    return [r["name"] for r in json.loads(path.read_text()) if r.get("status") == "skip"]


def run_checks(checks: list[core.Registered], ctx: core.Context, no_basin: bool) -> list[core.Result]:
    results: list[core.Result] = []
    try:
        if any(c.needs_basin for c in checks) and not no_basin:
            ctx.basin = core.start_basin(ctx.work)
        for c in checks:
            started = time.monotonic()
            if c.needs_basin and ctx.basin is None:
                res = core.Result(c.name, "skip", "the basin is not running (--no-basin)")
            else:
                try:
                    out = c.fn(ctx)
                    passed, detail = out if isinstance(out, tuple) else (out, "")
                    status = "skip" if passed == core.SKIP else ("pass" if passed else "fail")
                    res = core.Result(c.name, status, str(detail))
                except Exception as err:  # noqa: BLE001 - a crash is a failure
                    res = core.Result(c.name, "fail", f"{err!r}\n{traceback.format_exc()[-1500:]}")
            res.seconds = round(time.monotonic() - started, 2)
            results.append(res)
            print(f"{res.status.upper():4}  {res.name}  ({res.seconds}s)", flush=True)
            if res.status != "pass" and res.detail:
                print("      " + res.detail.strip().replace("\n", "\n      ")[:2000], flush=True)
    finally:
        if ctx.basin is not None:
            ctx.basin.stop()
    return results


def main() -> int:
    parser = argparse.ArgumentParser(prog="drill")
    parser.add_argument("--stage", action="append", default=[], help="run only these stages")
    parser.add_argument("--skip-stage", action="append", default=[], help="skip these stages")
    parser.add_argument("--require", action="append", default=[],
                        help="fail when this check skips")
    parser.add_argument("--out", type=Path, default=core.TARGET / "drill" / "results.json",
                        help="the results file")
    parser.add_argument("--merge", nargs="+", type=Path,
                        help="judge the matrix over these results files; run no check")
    parser.add_argument("--skipped", type=Path, help="print the skipped checks of a results file")
    parser.add_argument("--waived", action="store_true",
                        help="print the PITCH rows that count as waivers")
    parser.add_argument("--list", action="store_true", help="list the checks and exit")
    parser.add_argument("--no-basin", action="store_true", help="skip checks that need the basin")
    args = parser.parse_args()
    if args.waived:
        print("\n".join(map(str, waived_rows())))
        return 0
    if args.skipped:
        print("\n".join(skipped_names(args.skipped)))
        return 0
    load_checks()
    if args.merge:
        results = merge_results(args.merge)
        full = True
        selected = None
    else:
        checks = [c for c in core.REGISTRY
                  if (not args.stage or c.stage in args.stage) and c.stage not in args.skip_stage]
        if args.list:
            for c in checks:
                print(c.name)
            return 0
        results = run_checks(checks, core.Context(work=core.scratch()), args.no_basin)
        full = not args.stage and not args.skip_stage
        selected = {c.name for c in checks}
    results = require(results, args.require)
    results.append(matrix_result(results, full, selected))
    print(f"{results[-1].status.upper():4}  {results[-1].name}", flush=True)
    # The matrix detail also counts the waived rows, so print it on a pass too.
    print("      " + results[-1].detail, flush=True)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps([r.__dict__ for r in results], indent=2))
    counts = {s: sum(r.status == s for r in results) for s in ("pass", "fail", "skip")}
    print(json.dumps(counts))
    if counts["fail"]:
        return 1
    # A clean run keeps no work directory; a failed run keeps them to read.
    core.remove_scratch()
    return 0


if __name__ == "__main__":
    sys.exit(main())
