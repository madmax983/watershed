"""Run the drill: `python3 -m tools.drill [--stage S] [--skip-stage S] [--list] [--no-basin]`.

Writes `target/drill/results.json`. Exit 0 if no check failed, 1 otherwise.
A skipped check is printed as SKIP with its reason.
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


PITCH_CHECK = re.compile(r"check: `?([a-z0-9_]+\.[a-z0-9_]+)`?")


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


def matrix_result(results: list[core.Result], full: bool) -> core.Result:
    """R11: every check that PITCH.md names ran and passed.

    In a partial run, only the named checks that ran are judged.
    """
    status = {r.name: r.status for r in results}
    named = pitch_checks()
    bad = [f"{name} (rows {rows}): {status.get(name, 'did not run')}"
           for name, rows in sorted(named.items())
           if (full or name in status) and status.get(name) != "pass"]
    rows = sum(len(r) for r in named.values())
    if bad:
        return core.Result("matrix.pitch_checks_passed", "fail", "; ".join(bad))
    judged = sum(1 for n in named if n in status)
    return core.Result("matrix.pitch_checks_passed", "pass",
                       f"{rows} rows; {judged} of {len(named)} named checks ran and passed")


def main() -> int:
    parser = argparse.ArgumentParser(prog="drill")
    parser.add_argument("--stage", action="append", default=[], help="run only these stages")
    parser.add_argument("--skip-stage", action="append", default=[], help="skip these stages")
    parser.add_argument("--list", action="store_true", help="list the checks and exit")
    parser.add_argument("--no-basin", action="store_true", help="skip checks that need the basin")
    args = parser.parse_args()
    for name in STAGE_MODULES:
        importlib.import_module(f"tools.drill.{name}")
    checks = [c for c in core.REGISTRY
              if (not args.stage or c.stage in args.stage) and c.stage not in args.skip_stage]
    if args.list:
        for c in checks:
            print(c.name)
        return 0
    ctx = core.Context(work=core.scratch())
    results: list[core.Result] = []
    try:
        if any(c.needs_basin for c in checks) and not args.no_basin:
            core.build_binaries()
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
    results.append(matrix_result(results, full=not args.stage and not args.skip_stage))
    print(f"{results[-1].status.upper():4}  {results[-1].name}", flush=True)
    if results[-1].status != "pass":
        print("      " + results[-1].detail, flush=True)
    out = core.TARGET / "drill" / "results.json"
    out.write_text(json.dumps([r.__dict__ for r in results], indent=2))
    counts = {s: sum(r.status == s for r in results) for s in ("pass", "fail", "skip")}
    print(json.dumps(counts))
    return 1 if counts["fail"] else 0


if __name__ == "__main__":
    sys.exit(main())
