"""Run the drill: `python3 -m tools.drill [--stage NAME ...] [--list] [--no-basin]`.

Writes `target/drill/results.json`. Exit 0 if no check failed, 1 otherwise.
A skipped check is printed as SKIP with its reason.
"""

from __future__ import annotations

import argparse
import importlib
import json
import pkgutil
import sys
import time
import traceback

from . import core

STAGE_MODULES = sorted(
    m.name for m in pkgutil.iter_modules(__path__) if m.name.startswith("act")
    or m.name in ("ridealong", "matrix")
)


def main() -> int:
    parser = argparse.ArgumentParser(prog="drill")
    parser.add_argument("--stage", action="append", default=[], help="run only these stages")
    parser.add_argument("--list", action="store_true", help="list the checks and exit")
    parser.add_argument("--no-basin", action="store_true", help="skip checks that need the basin")
    args = parser.parse_args()
    for name in STAGE_MODULES:
        importlib.import_module(f"tools.drill.{name}")
    checks = [c for c in core.REGISTRY if not args.stage or c.stage in args.stage]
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
    out = core.TARGET / "drill" / "results.json"
    out.write_text(json.dumps([r.__dict__ for r in results], indent=2))
    counts = {s: sum(r.status == s for r in results) for s in ("pass", "fail", "skip")}
    print(json.dumps(counts))
    return 1 if counts["fail"] else 0


if __name__ == "__main__":
    sys.exit(main())
