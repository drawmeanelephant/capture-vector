#!/usr/bin/env python3
"""Regression tests for scripts/manifest-tables.py and its capture-script wiring."""

from __future__ import annotations

import re
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "manifest-tables.py"


def run_cli(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["python3", str(SCRIPT), *args],
        capture_output=True,
        text=True,
    )


class ManifestTableTests(unittest.TestCase):
    def write_manifest(self, tmp: Path, text: str) -> Path:
        path = tmp / "MANIFEST.toml"
        path.write_text(textwrap.dedent(text).lstrip())
        return path

    def test_extract_returns_named_tables_in_requested_order(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            manifest = self.write_manifest(
                Path(raw_tmp),
                """\
                schema_version = 1

                [content_audit]
                # audit comment
                tool_id = "boris-content-audit/0.2.0"

                [migration_lab]
                # lab comment
                tool_id = "boris-migration-lab/0.8.1"
                """,
            )

            result = run_cli("extract", str(manifest), "migration_lab", "content_audit")

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                result.stdout,
                '[migration_lab]\n# lab comment\ntool_id = "boris-migration-lab/0.8.1"\n'
                "\n"
                '[content_audit]\n# audit comment\ntool_id = "boris-content-audit/0.2.0"\n',
            )

    def test_extract_includes_nested_tables_owned_by_the_named_table(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            manifest = self.write_manifest(
                Path(raw_tmp),
                """\
                [lab_captures]
                tool_id = "boris-migration-lab/0.8.1"

                [lab_captures.files]
                "captures/lab/mode/report.json" = "abc"

                [content_audit]
                tool_id = "boris-content-audit/0.2.0"
                """,
            )

            result = run_cli("extract", str(manifest), "lab_captures")

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("[lab_captures.files]", result.stdout)
            self.assertNotIn("[content_audit]", result.stdout)

    def test_remove_preserves_tables_that_follow_the_removed_table(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            manifest = self.write_manifest(
                Path(raw_tmp),
                """\
                schema_version = 1
                "captures/happy/build/stdout.txt" = "abc"

                [lab_captures]
                tool_id = "boris-migration-lab/0.8.1"

                [lab_captures.files]
                "captures/lab/mode/report.json" = "def"

                [content_audit]
                tool_id = "boris-content-audit/0.2.0"
                """,
            )

            result = run_cli("remove", str(manifest), "lab_captures")

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn("[lab_captures]", result.stdout)
            self.assertNotIn("captures/lab/mode/report.json", result.stdout)
            self.assertIn('"captures/happy/build/stdout.txt" = "abc"', result.stdout)
            self.assertIn("[content_audit]", result.stdout)

    def test_missing_tables_are_empty_on_extract_and_a_no_op_on_remove(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            manifest = self.write_manifest(Path(raw_tmp), "schema_version = 1\n")

            extracted = run_cli("extract", str(manifest), "content_audit")
            removed = run_cli("remove", str(manifest), "content_audit")

            self.assertEqual(extracted.returncode, 0, extracted.stderr)
            self.assertEqual(extracted.stdout, "")
            self.assertEqual(removed.returncode, 0, removed.stderr)
            self.assertEqual(removed.stdout, "schema_version = 1\n")


class CaptureScriptWiringTests(unittest.TestCase):
    def test_capture_fixtures_preserves_pin_tables_and_lab_provenance_explicitly(self) -> None:
        text = (ROOT / "scripts" / "capture-fixtures.sh").read_text()
        match = re.search(r'manifest-tables\.py" extract[^\n]+', text)
        self.assertIsNotNone(match, "capture-fixtures.sh does not extract through manifest-tables.py")
        extraction = match.group(0)
        self.assertIn("migration_lab", extraction)
        self.assertIn("content_audit", extraction)
        self.assertIn("lab_captures", extraction)

    def test_capture_lab_fixtures_removes_only_the_table_it_rewrites(self) -> None:
        text = (ROOT / "scripts" / "capture-lab-fixtures.sh").read_text()
        self.assertIn('manifest-tables.py" remove "$MANIFEST" lab_captures', text)


if __name__ == "__main__":
    unittest.main()
