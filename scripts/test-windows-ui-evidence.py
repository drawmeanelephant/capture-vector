#!/usr/bin/env python3
"""Unit tests for scripts/windows-ui-evidence.py's pure evidence helpers."""

from __future__ import annotations

import importlib.util
import os
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
MODULE_PATH = ROOT / "scripts" / "windows-ui-evidence.py"

spec = importlib.util.spec_from_file_location("windows_ui_evidence", MODULE_PATH)
if spec is None or spec.loader is None:
    raise RuntimeError(f"cannot load {MODULE_PATH}")
evidence = importlib.util.module_from_spec(spec)
sys.modules["windows_ui_evidence"] = evidence
spec.loader.exec_module(evidence)


class RasterizerTests(unittest.TestCase):
    def test_warp_is_software(self) -> None:
        self.assertEqual(
            evidence.classify_rasterizer(["rune: GPU wgpu Dx12/Cpu WARP"], []),
            "software",
        )

    def test_basic_render_driver_is_software(self) -> None:
        self.assertEqual(
            evidence.classify_rasterizer([], ["Microsoft Basic Render Driver"]),
            "software",
        )

    def test_vendor_without_software_marker_is_only_hardware_advertised(self) -> None:
        self.assertEqual(
            evidence.classify_rasterizer(["rune: GPU wgpu Dx12"], ["NVIDIA RTX"]),
            "hardware-advertised",
        )

    def test_unknown_without_adapter_facts(self) -> None:
        self.assertEqual(evidence.classify_rasterizer([], []), "unknown")


class EvidenceHelperTests(unittest.TestCase):
    def test_environment_recording_is_whitelisted_and_drops_secret_looking_keys(self) -> None:
        env = {
            "CV_EDIT": "content/index.md",
            "CV_LOG": "info",
            "HOME": "/home/example",
            "CV_NOSTR_NSEC": "not-recorded",
            "API_TOKEN": "not-recorded",
        }
        self.assertEqual(
            evidence.recordable_env(env),
            {"CV_EDIT": "content/index.md", "CV_LOG": "info"},
        )

    def test_parse_runs_tsv_counts_failures(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "runs.tsv"
            path.write_text("scenes\tpages\t0\t12\ninteract\tpointer\t65\t34\n", encoding="utf-8")
            parsed = evidence.parse_runs_tsv(path)
        self.assertTrue(parsed["exists"])
        self.assertEqual(parsed["rows"], 2)
        self.assertEqual(parsed["failures"], 1)
        self.assertEqual(parsed["failure_labels"], ["interact:pointer exit 65"])

    def test_parse_script_lines_separates_done_error_marks_and_window(self) -> None:
        parsed = evidence.parse_script_lines(
            [
                "rune-script-window editor-1-1",
                "rune-mark saved 3.8 3.800",
                "rune-script-done 5.2 5.201",
            ]
        )
        self.assertEqual(parsed["window"], "editor-1-1")
        self.assertEqual(len(parsed["marks"]), 1)
        self.assertIsNotNone(parsed["done"])
        self.assertIsNone(parsed["error"])

    def test_editor_window_title_is_exact_enough_to_avoid_workspace_titles(self) -> None:
        self.assertTrue(evidence.is_editor_window({"title": "Capture Vector — editor"}))
        self.assertFalse(evidence.is_editor_window({"title": "editor-workspace — Capture Vector"}))

    def test_payload_scrub_redacts_home_path_spellings(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            payload = Path(tmp)
            text = payload / "transcript.jsonl"
            home = b"C:\\Users\\operator"
            doubled_home = home.replace(b"\\", b"\\\\")
            slash_home = home.replace(b"\\", b"/")
            text.write_bytes(home + b"\\x " + doubled_home + b"\\y " + slash_home + b"/z")
            env = {"HOME": "/home/operator", "USERPROFILE": "C:\\Users\\operator"}
            with mock.patch.dict(os.environ, env, clear=False):
                changed = evidence.scrub_home_paths(payload)
            scrubbed = text.read_bytes()
        self.assertEqual(changed, 1)
        self.assertNotIn(b"Users\\operator", scrubbed)
        self.assertNotIn(b"Users/operator", scrubbed)
        self.assertIn(b"~\\x", scrubbed)

    def test_package_artifacts_writes_bundle_summary_and_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            run = root / "run-test"
            (run / "metadata").mkdir(parents=True)
            (run / "commands").mkdir()
            (run / "transcript.jsonl").write_text('{"event":"test"}\n', encoding="utf-8")
            status = {"run_key": "test", "commit": "abc", "phase_outcomes": {}, "blockers": []}
            artifact = evidence.package_artifacts(run, root, status)
            bundle = artifact / "windows-ui-evidence-abc.tar.gz"
            with tarfile.open(bundle) as tar:
                names = set(tar.getnames())
            manifest_exists = (artifact / "artifact-manifest.json").exists()
            summary_exists = (artifact / "summary.md").exists()
        self.assertTrue(manifest_exists)
        self.assertTrue(summary_exists)
        self.assertIn("status.json", names)
        self.assertIn("transcript.jsonl", names)

    def test_evidence_gaps_name_missing_native_scope(self) -> None:
        gaps = evidence.evidence_gaps(
            {
                "pointer": {
                    "outcome": "script-error",
                    "script": {"error": "rune-script-error 1.0 1.0 no frame"},
                    "screen_recording": {"status": "unavailable", "blocker": "ffmpeg is not on PATH"},
                    "uia": {"captured": False, "error": "no visible process window was enumerated"},
                }
            },
            {
                "outcome": "script-done",
                "save_evidence": {"saved_marker_present": False},
                "dirty_close": {"reopened": False, "blocker": "no new editor hwnd appeared"},
                "screen_recording": {"status": "captured"},
            },
        )
        text = "\n".join(gaps)
        self.assertIn("pointer --window-script did not complete", text)
        self.assertIn("ffmpeg is not on PATH", text)
        self.assertIn("UIA tree was not captured", text)
        self.assertIn("editor save evidence", text)
        self.assertIn("dirty-close reopen evidence", text)

    def test_summary_states_evidence_boundary(self) -> None:
        summary = evidence.build_summary({"phase_outcomes": {}, "blockers": []})
        self.assertIn("not a Windows support claim", summary)
        self.assertIn("--window-script", summary)
        self.assertIn("transcript.jsonl", summary)


if __name__ == "__main__":
    unittest.main()
