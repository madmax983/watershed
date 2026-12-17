#!/usr/bin/env python3
"""Contract sweep for invariant I-4.

Each seeded break goes into a copy of the workspace. The build must fail
and name the field. The unbroken copy must build. Then the release check
must name the deploy order for the canary break.

Exit 0 when every expectation holds, 1 otherwise.
Usage: tools/contract_sweep.py [--skip-release-check]
With --skip-release-check, the release parts print SKIP, never PASS.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
API = "crates/watershed-station/src/api.rs"
# A shared CARGO_TARGET_DIR is used as it is, so the sweep makes no second
# target directory. Without one, the sweep builds in target/sweep.
SWEEP_TARGET = os.environ.get("CARGO_TARGET_DIR") or str(ROOT / "target" / "sweep")


@dataclass(frozen=True)
class Mutation:
    """One seeded break: replace `old` with `new` in `path`."""

    name: str
    path: str
    old: str
    new: str
    field: str
    # "build": the workspace build fails. "release": the build passes (both
    # ends share one Rust type) and only the release check sees the break.
    caught_by: str = "build"


MUTATIONS = [
    Mutation(
        "level.stage_cm not sent",
        API,
        '    #[cfg_attr(feature = "canary", serde(skip_serializing))]\n    pub stage_cm: u32,',
        "    #[serde(skip_serializing)]\n    pub stage_cm: u32,",
        "stage_cm",
    ),
    Mutation(
        "level.discharge_lps renamed",
        API,
        "    /// Discharge, in litres per second.\n    pub discharge_lps: u32,\n    /// When the last",
        '    /// Discharge, in litres per second.\n    #[serde(rename = "discharge")]\n'
        "    pub discharge_lps: u32,\n    /// When the last",
        "discharge_lps",
        "release",
    ),
    Mutation(
        "rain.mm not accepted",
        API,
        "    /// Rain, in millimetres.\n    pub mm: u32,",
        "    /// Rain, in millimetres.\n    #[serde(skip_deserializing)]\n    pub mm: u32,",
        "mm",
    ),
    Mutation(
        "basin.total not sent",
        API,
        "    /// The basin total as this member sees it.\n    pub total: u64,",
        "    /// The basin total as this member sees it.\n"
        "    #[serde(skip_serializing)]\n    pub total: u64,",
        "total",
    ),
]


def copy_tree(dest: Path) -> None:
    """Copy the sources the build needs into `dest`."""
    # New mtimes on purpose: cargo hashes path sources relative to the
    # workspace root, so old mtimes would reuse a stale build of a mutant.
    for name in ("Cargo.toml", "Cargo.lock", "clippy.toml"):
        shutil.copy(ROOT / name, dest / name)
    shutil.copytree(ROOT / "contracts", dest / "contracts", copy_function=shutil.copy)
    shutil.copytree(
        ROOT / "crates",
        dest / "crates",
        ignore=shutil.ignore_patterns("target", ".watershed"),
        copy_function=shutil.copy,
    )


def check(tree: Path, extra: list[str] | None = None) -> subprocess.CompletedProcess:
    """`cargo check` the confluence in `tree`, sharing the main target dir."""
    env = dict(os.environ, CARGO_TARGET_DIR=SWEEP_TARGET)
    return subprocess.run(
        ["cargo", "check", "-q", "-p", "watershed-confluence", *(extra or [])],
        cwd=tree,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )


def release_break(tree: Path, field: str) -> tuple[bool, str]:
    """The mutant tree against release 1 must be unsafe and name `field`."""
    if shutil.which("autumn") is None:
        return False, "the autumn CLI is not on PATH"
    env = dict(os.environ, CARGO_TARGET_DIR=SWEEP_TARGET)
    out = subprocess.run(
        ["autumn", "contracts", "check", "--against", "contracts/release-1.json"],
        cwd=tree, env=env, capture_output=True, text=True, check=False,
    )
    ok = out.returncode in (1, 3) and field in out.stdout
    return ok, f"exit {out.returncode}: {out.stdout[-400:]}{out.stderr[-200:]}"


def release_check() -> list[str]:
    """The canary bundle against release 1 must say: callers first (exit 3)."""
    problems = []
    with tempfile.TemporaryDirectory() as tmp:
        bundle = Path(tmp) / "canary.json"
        export = subprocess.run(
            ["autumn", "contracts", "export", "-p", "watershed-station",
             "--features", "watershed-station/canary", "--out", str(bundle)],
            cwd=ROOT, capture_output=True, text=True, check=False,
        )
        if export.returncode != 0:
            return [f"export failed: {export.stderr.strip()[-400:]}"]
        verdict = subprocess.run(
            ["autumn", "contracts", "check", "--against", "contracts/release-1.json",
             "--current", str(bundle)],
            cwd=ROOT, capture_output=True, text=True, check=False,
        )
        if verdict.returncode != 3 or "stage_cm" not in verdict.stdout:
            problems.append(f"canary check: exit {verdict.returncode}, want 3 naming stage_cm")
        strict = subprocess.run(
            ["autumn", "contracts", "check", "--against", "contracts/release-1.json",
             "--current", str(bundle), "--order", "callee-first"],
            cwd=ROOT, capture_output=True, text=True, check=False,
        )
        if strict.returncode != 1:
            problems.append(f"callee-first check: exit {strict.returncode}, want 1")
    # Act 5 adds station routes that the confluence calls, so the station
    # deploys first. Without the order the check exits 3, which is correct.
    same = subprocess.run(
        ["autumn", "contracts", "check", "--against", "contracts/release-1.json",
         "--order", "callee-first"],
        cwd=ROOT, capture_output=True, text=True, check=False,
    )
    if same.returncode != 0:
        problems.append(f"unbroken tree against release 1 (callee first): exit {same.returncode}, want 0")
    return problems


def main() -> int:
    release = "--skip-release-check" not in sys.argv
    results = []
    skipped = []
    with tempfile.TemporaryDirectory() as tmp:
        tree = Path(tmp)
        copy_tree(tree)
        clean = check(tree)
        results.append(("unbroken tree builds", clean.returncode == 0, clean.stderr[-400:]))
        canary = check(tree, ["--features", "watershed-station/canary"])
        results.append((
            "canary feature fails the build and names stage_cm",
            canary.returncode != 0 and "stage_cm" in canary.stderr,
            canary.stderr[-400:],
        ))
        for m in MUTATIONS:
            path = tree / m.path
            original = path.read_text()
            if m.old not in original:
                results.append((m.name, False, "the seed text is not in the source"))
                continue
            path.write_text(original.replace(m.old, m.new, 1))
            out = check(tree)
            if m.caught_by == "build":
                ok = out.returncode != 0 and "wire contract broken" in out.stderr
                ok = ok and m.field in out.stderr
                results.append((m.name, ok, out.stderr[-400:]))
            elif release:
                ok, detail = release_break(tree, m.field)
                results.append((m.name, ok and out.returncode == 0, detail))
            else:
                results.append((f"{m.name}: the build passes", out.returncode == 0,
                                out.stderr[-400:]))
                skipped.append(f"{m.name}: the release check (--skip-release-check)")
            path.write_text(original)
        # The checks share the target with the main tree, and cargo keys a
        # path crate by its place in the workspace. Check the restored tree
        # again, so that no mutant artefact stays newer than the main sources.
        again = check(tree)
        results.append(("restored tree builds again", again.returncode == 0, again.stderr[-400:]))
    if not release:
        skipped.append("release check names the deploy order (--skip-release-check)")
    elif shutil.which("autumn") is None:
        results.append(("release check", False, "the autumn CLI is not on PATH"))
    else:
        problems = release_check()
        results.append(("release check names the deploy order", not problems, "; ".join(problems)))
    for name, ok, detail in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
        if not ok:
            print(f"      {detail.strip()}")
    for name in skipped:
        print(f"SKIP  {name}")
    print(json.dumps({"passed": sum(ok for _, ok, _ in results), "total": len(results),
                      "skipped": len(skipped)}))
    return 0 if all(ok for _, ok, _ in results) else 1


if __name__ == "__main__":
    sys.exit(main())
