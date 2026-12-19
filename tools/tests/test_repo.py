"""Unit tests for verify.sh, the cargo registry lookup and the docs.

Run: `python3 -m unittest discover -s tools/tests -t .`
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools import contract_sweep
from tools.drill import __main__ as runner
from tools.drill import core

VERIFY = core.ROOT / "verify.sh"
BASH = shutil.which("bash") or "/bin/bash"


class ContractSweepWorkspace(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cargo"), "Cargo loads the workspace snapshot")
    def test_cargo_can_load_the_workspace_copy(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            contract_sweep.copy_tree(Path(tmp))
            result = subprocess.run(
                ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"],
                cwd=tmp, capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)


def verify_functions() -> set[str]:
    """The shell functions that verify.sh defines."""
    return set(re.findall(r"^([a-z_]+)\(\) *\{", VERIFY.read_text(), re.M))


def have_definition() -> str:
    """The `have` function of verify.sh, as written."""
    for line in VERIFY.read_text().splitlines():
        if line.startswith("have()"):
            return line
    raise AssertionError("verify.sh defines no have()")


class VerifyHave(unittest.TestCase):
    """verify.sh: `have` finds programs only, never a shell function."""

    def have(self, name: str, path: str) -> int:
        script = f"{have_definition()}\n{name}() {{ :; }}\nhave {name}\n"
        return subprocess.run([BASH, "-c", script], env={"PATH": path},
                              check=False).returncode

    def test_a_function_of_the_same_name_is_not_a_program(self):
        with tempfile.TemporaryDirectory() as empty:
            self.assertNotEqual(self.have("verus", empty), 0)

    def test_every_have_call_ignores_the_functions_of_verify(self):
        called = set(re.findall(r"\bhave ([A-Za-z0-9_-]+)", VERIFY.read_text()))
        self.assertIn("verus", called)
        with tempfile.TemporaryDirectory() as empty:
            for name in sorted(called | (verify_functions() & called)):
                with self.subTest(name=name):
                    self.assertNotEqual(self.have(name, empty), 0)

    def test_a_program_on_path_is_found(self):
        with tempfile.TemporaryDirectory() as bin_dir:
            tool = Path(bin_dir, "verus")
            tool.write_text("#!/bin/sh\nexit 0\n")
            tool.chmod(0o755)
            self.assertEqual(self.have("verus", bin_dir), 0)

    def test_the_tool_step_runs_every_tool_test_file(self):
        text = VERIFY.read_text()
        self.assertIn("unittest discover -s tools/tests", text)


class CargoRegistry(unittest.TestCase):
    """The drill finds crate sources under CARGO_HOME, not a fixed home."""

    def make(self, home: Path, index: str, name: str) -> Path:
        crate = home / "registry" / "src" / index / name
        crate.mkdir(parents=True)
        return crate

    def test_cargo_home_wins(self):
        with tempfile.TemporaryDirectory() as tmp:
            crate = self.make(Path(tmp), "index.example-0123", "autumn-web-0.12.0")
            with mock.patch.dict(os.environ, {"CARGO_HOME": tmp}):
                self.assertEqual(core.registry_crate("autumn-web-0.12.0"), crate)

    def test_without_cargo_home_it_reads_the_home_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            crate = self.make(Path(tmp, ".cargo"), "index.other-9", "autumn-ui-0.12.0")
            env = {k: v for k, v in os.environ.items() if k != "CARGO_HOME"}
            with mock.patch.dict(os.environ, env, clear=True), \
                    mock.patch.object(Path, "home", lambda: Path(tmp)):
                self.assertEqual(core.registry_crate("autumn-ui-0.12.0"), crate)

    def test_a_missing_crate_gives_a_path_that_does_not_exist(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.dict(os.environ, {"CARGO_HOME": tmp}):
            found = core.registry_crate("autumn-web-0.12.0")
            self.assertFalse(found.exists())
            self.assertTrue(str(found).startswith(tmp))

    def test_no_drill_module_names_a_fixed_registry(self):
        for path in sorted((core.ROOT / "tools" / "drill").glob("*.py")):
            with self.subTest(path=path.name):
                text = path.read_text()
                self.assertNotIn("/root/.cargo", text)
                self.assertNotIn("index.crates.io-", text)


class ProofNumbers(unittest.TestCase):
    """A `V-n (verus/src/<file>.rs)` cite matches the model in that file."""

    def test_each_cite_names_the_model_of_its_file(self):
        cite = re.compile(r"V-(\d) \(verus/src/([a-z_]+)\.rs\)")
        files = [*(core.ROOT / "tools").rglob("*.py"), *(core.ROOT / "docs").rglob("*.md"),
                 core.ROOT / "README.md", core.ROOT / "PITCH.md", core.ROOT / "FINDINGS.md"]
        seen = 0
        for path in files:
            for number, name in cite.findall(path.read_text()):
                head = (core.ROOT / "verus" / "src" / f"{name}.rs").read_text().splitlines()[0]
                seen += 1
                with self.subTest(path=str(path), cite=f"V-{number} {name}"):
                    self.assertIn(f"V-{number}:", head)
        self.assertGreater(seen, 0)


# Named in PITCH.md; another change registers it. Remove from this set
# when `python3 -m tools.drill --list` shows it.
REGISTERED_ELSEWHERE: set[str] = set()


class PitchChecks(unittest.TestCase):
    """Every check that PITCH.md names is registered with the drill."""

    def test_every_named_check_is_registered(self):
        runner.load_checks()
        registered = {c.name for c in core.REGISTRY}
        named = runner.pitch_checks()
        self.assertEqual(sum(len(rows) for rows in named.values()), 62)
        for name, rows in sorted(named.items()):
            if name in REGISTERED_ELSEWHERE and name not in registered:
                continue
            with self.subTest(name=name, rows=rows):
                self.assertIn(name, registered)

    def test_rows_14_17_and_20_name_their_own_checks(self):
        by_row = {row: name for name, rows in runner.pitch_checks().items() for row in rows}
        self.assertEqual(by_row[14], "iroh.doctor_reports_iroh_and_cluster_risks")
        self.assertEqual(by_row[17], "iroh.cluster_admission_and_shared_total")
        self.assertEqual(by_row[20], "act2.base_urls_client_over_iroh")


class StartCommandEverywhere(unittest.TestCase):
    """R1: the docs name tools/basin.sh as the start command."""

    def test_no_doc_starts_the_basin_with_cargo_run(self):
        docs = [core.ROOT / n for n in ("README.md", "PITCH.md", "CLAUDE.md")]
        docs += sorted((core.ROOT / "docs").rglob("*.md"))
        for path in docs:
            with self.subTest(path=path.name):
                self.assertNotIn("cargo run -p watershed-confluence", path.read_text())


class UpstreamDrafts(unittest.TestCase):
    """R12: each draft row links its upstream issue or says why it is not filed."""

    ISSUE = re.compile(r"^\[#(\d+)\]\(https://github\.com/autumn-foundation/autumn/issues/\1\)$")

    def test_each_draft_is_filed_or_says_why_not(self):
        upstream = core.ROOT / "docs" / "upstream"
        drafts = sorted(p.name for p in upstream.glob("0*.md"))
        index = upstream.joinpath("README.md").read_text()
        rows = [line.split("|") for line in index.splitlines() if "](0" in line]
        self.assertEqual(sorted(re.search(r"\]\((0[^)]+)\)", r[3]).group(1) for r in rows), drafts)
        filed = 0
        for row in rows:
            cell = row[4].strip()
            with self.subTest(row=row[1].strip()):
                if self.ISSUE.match(cell):
                    filed += 1
                else:
                    self.assertTrue(cell.startswith("not filed: "), cell)
        count = f"{filed} of the {len(drafts)} drafts are filed"
        self.assertIn(count, index)
        self.assertIn(count, (core.ROOT / "FINDINGS.md").read_text())


class CorsHeader(unittest.TestCase):
    """F-22: the drill gives the edge node no CORS response header."""

    def test_act4_passes_no_cors_response_header(self):
        text = (core.ROOT / "tools" / "drill" / "act4_estuary.py").read_text()
        self.assertNotIn("access-control-allow-origin", text.lower())


class TakeoverWhileBusy(unittest.TestCase):
    """The README tells what the console draws while the standby serves a station."""

    def test_the_readme_says_the_other_takeovers_are_disabled(self):
        panel = (core.ROOT / "crates" / "watershed-ui" / "src" / "components"
                 / "coverage.rs").read_text()
        self.assertIn('type="button" disabled', panel)
        self.assertIn('"The standby serves "', panel)
        readme = " ".join((core.ROOT / "README.md").read_text().split())
        self.assertIn("the other takeover buttons are disabled", readme)
        self.assertIn("says which station the standby serves", readme)
        self.assertNotIn("does not show the takeover control", readme)


if __name__ == "__main__":
    unittest.main()
