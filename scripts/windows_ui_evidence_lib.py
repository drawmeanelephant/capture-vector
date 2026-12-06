#!/usr/bin/env python3
"""Pure evidence-shape helpers for scripts/windows-ui-evidence.py."""

from __future__ import annotations

import json
import os
import shutil
from pathlib import Path
from typing import Any

ARTIFACT_SCHEMA = "capture-vector-windows-ui-evidence/v1"

def parse_runs_tsv(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {"exists": False}
    rows = []
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        parts = line.split("\t")
        if len(parts) == 4:
            try:
                rows.append({"phase": parts[0], "label": parts[1], "exit_code": int(parts[2]), "duration_ms": int(parts[3])})
            except ValueError:
                continue
    failures = [row for row in rows if row["exit_code"] != 0]
    return {
        "exists": True,
        "rows": len(rows),
        "failures": len(failures),
        "failure_labels": [f"{row['phase']}:{row['label']} exit {row['exit_code']}" for row in failures],
    }


def editor_script() -> list[dict[str, Any]]:
    return [
        {"t": 0.8, "type": "tap", "key": "editor-body"},
        {"t": 1.0, "type": "type", "text": "cv windows evidence typed input"},
        {"t": 2.6, "type": "key", "name": "s", "cmd": True},
        {"t": 3.8, "type": "mark", "name": "saved"},
        {"t": 4.0, "type": "type", "text": " CV-DIRTY-TAIL"},
        {"t": 5.0, "type": "mark", "name": "dirty"},
        {"t": 5.2, "type": "mark", "name": "end"},
    ]


def collect_gpu_line(ui_out: Path) -> list[str]:
    gpu_log = ui_out / "env" / "gpu.txt"
    if not gpu_log.exists():
        return []
    return [line.strip() for line in gpu_log.read_text(encoding="utf-8", errors="replace").splitlines() if "rune: GPU" in line]


def read_video_names(metadata_dir: Path) -> list[str]:
    path = metadata_dir / "video-controllers.json"
    if not path.exists():
        return []
    try:
        value = json.loads(path.read_text(encoding="utf-8-sig", errors="replace"))
    except json.JSONDecodeError:
        return []
    items = value if isinstance(value, list) else [value]
    return [str(item.get("Name", "")) for item in items if isinstance(item, dict)]


def copy_tree_if_exists(source: Path, destination: Path) -> None:
    if source.exists():
        shutil.copytree(source, destination, dirs_exist_ok=True)


def home_path_needles() -> list[bytes]:
    candidates = []
    for key in ("HOME", "USERPROFILE"):
        value = os.environ.get(key)
        if value and value not in candidates:
            candidates.append(value)
    needles: list[bytes] = []
    for value in sorted(candidates, key=len, reverse=True):
        for variant in (value, value.replace("\\", "\\\\"), value.replace("\\", "/")):
            encoded = variant.encode("utf-8", errors="ignore")
            if encoded and encoded not in needles:
                needles.append(encoded)
    return needles


def scrub_home_paths(payload: Path) -> int:
    """Redact operator-home absolute paths from payload text copies.

    The raw run directory stays local to the runner; the uploaded artifact is
    public. Replacing home prefixes with `~` preserves the command shape
    without publishing machine-specific account paths.
    """
    needles = home_path_needles()
    if not needles:
        return 0
    binary_suffixes = {".png", ".mp4", ".mov", ".tgz", ".gz", ".bin"}
    changed = 0
    for path in payload.rglob("*"):
        if not path.is_file() or path.suffix.lower() in binary_suffixes:
            continue
        data = path.read_bytes()
        scrubbed = data
        for needle in needles:
            scrubbed = scrubbed.replace(needle, b"~")
        if scrubbed != data:
            path.write_bytes(scrubbed)
            changed += 1
    return changed


def evidence_gaps(native_reports: dict[str, Any] | None, editor_report: dict[str, Any] | None) -> list[str]:
    gaps: list[str] = []
    for name, report in sorted((native_reports or {}).items()):
        outcome = report.get("outcome")
        if report.get("after_script_error"):
            gaps.append(f"{name} post-script evidence probe failed: {report['after_script_error']}")
        if outcome != "script-done":
            detail = (report.get("script") or {}).get("error") or report.get("error") or "no completion line was observed"
            gaps.append(f"{name} --window-script did not complete: {outcome}; {detail}")
        recording = report.get("screen_recording") or {}
        if recording.get("status") != "captured":
            gaps.append(
                f"{name} desktop video was not captured: {recording.get('status', 'missing')}; "
                f"{recording.get('blocker') or recording.get('log') or 'no recorder detail'}"
            )
        uia = report.get("uia") or {}
        if uia.get("captured") is not True:
            gaps.append(f"{name} UIA tree was not captured: {uia.get('error') or 'capture did not run'}")

    if editor_report:
        outcome = editor_report.get("outcome")
        if editor_report.get("after_script_error"):
            gaps.append(f"editor post-script evidence probe failed: {editor_report['after_script_error']}")
        if outcome != "script-done":
            detail = (editor_report.get("script") or {}).get("error") or editor_report.get("error") or "no completion line was observed"
            gaps.append(f"editor --window-script did not complete: {outcome}; {detail}")
        save = editor_report.get("save_evidence") or {}
        if save.get("saved_marker_present") is not True:
            gaps.append("editor save evidence is absent or did not contain the scripted save marker")
        dirty = editor_report.get("dirty_close") or {}
        if dirty.get("reopened") is not True:
            gaps.append(f"dirty-close reopen evidence was not captured: {dirty.get('blocker') or 'probe did not run'}")
        recording = editor_report.get("screen_recording") or {}
        if recording.get("status") != "captured":
            gaps.append(
                f"editor desktop video was not captured: {recording.get('status', 'missing')}; "
                f"{recording.get('blocker') or recording.get('log') or 'no recorder detail'}"
            )
    return gaps


def build_summary(status: dict[str, Any]) -> str:
    lines = [
        "# Windows UI evidence summary",
        "",
        f"- schema: `{ARTIFACT_SCHEMA}`",
        f"- commit: `{status.get('commit', 'unknown')}`",
        f"- run key: `{status.get('run_key', 'unknown')}`",
        f"- rasterizer classification: `{status.get('rasterizer', {}).get('classification', 'unknown')}`",
        "",
        "This bundle is environment evidence, not a Windows support claim. In particular, a WARP or Microsoft Basic Render Driver result says nothing about hardware GPUs, physical machines, IME, or interactive desktop variations.",
        "",
        "## Procedure outcomes",
        "",
    ]
    for name, outcome in sorted(status.get("phase_outcomes", {}).items()):
        lines.append(f"- `{name}`: {outcome}")
    lines.extend(["", "## Recorded blockers and limitations", ""])
    blockers = status.get("blockers", [])
    if blockers:
        for blocker in blockers:
            lines.append(f"- {blocker}")
    else:
        lines.append("- No environment blocker was recorded by the harness.")
    lines.extend(
        [
            "- `--window-script` is app-side scripted input in a real window. At the pinned Rune revision it cannot combine with `--tree` or `--video`, and it does not exercise the OS pointer-message path; this bundle therefore pairs headless element trees/videos with native logs, window inventories, UIA trees, traces, and any external desktop recording that gdigrab could produce.",
            "- Native IME composition, hardware-GPU diversity, physical machines, and Windows support breadth remain outside this evidence.",
            "",
            "See `artifact-manifest.json` for file hashes and `transcript.jsonl` inside the compressed bundle for the command transcript; operator-home absolute prefixes are redacted as `~` in the public artifact.",
        ]
    )
    return "\n".join(lines) + "\n"
