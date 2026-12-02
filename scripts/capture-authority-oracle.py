#!/usr/bin/env python3
"""Capture the pinned Boris write-authority oracle.

This is a black-box capture harness, not a reimplementation of Boris.  It runs
pinned Boris in disposable copies of the real happy corpus, checks which roots
appear for representative CLI shapes, and seeds sentinel files/directories at
implementation-internal sibling paths to prove whether Boris deletes/replaces
those paths on a subsequent run.  The generated JSON is the single artifact
that must be refreshed when the Boris pin moves.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile

REPO = pathlib.Path(__file__).resolve().parent.parent
CORPUS = REPO / "fixtures/corpus-src/happy"
DEFAULT_BORIS = pathlib.Path.home() / ".local/src/boris-0.9.0/zig-out/bin/boris"
OUT = REPO / "fixtures/boris-authority-oracle.json"

# The table is intentionally small and declarative. Every row marked with
# evidence is exercised below; entries without evidence are conservative
# fail-closed write-path spellings that are impractical to exercise without
# secrets or network state.
OUTPUT_FLAGS = [
    ("--html-dir", "html", ["cli.html-dir", "transient.html"]),
    ("--out", "ir", ["cli.ir-out", "transient.ir"]),
    ("--rag-dir", "rag", ["cli.rag-dir", "transient.rag"]),
    ("--context-dir", "context", ["cli.context-dir", "transient.context"]),
    ("--llms-path", "llms", ["cli.llms-path", "transient.llms"]),
    ("--rss-path", "rss", ["cli.rss-path", "transient.rss"]),
    ("--report", "report-file", ["cli.validate-report"]),
    ("--report-out", "report-file", []),
    ("--session-root", "session-store", []),
]

BOOLEAN_OUTPUTS = [
    ("--rag", "rag", "rag", ["cli.rag", "transient.rag"]),
    ("--context", "context", "context", ["cli.context", "transient.context"]),
    ("--llms", "llms.txt", "llms", ["cli.llms", "transient.llms"]),
    ("--rss", "rss.xml", "rss", ["cli.rss", "transient.rss"]),
    ("--no-rag", ".boris", "ir", ["cli.no-rag", "transient.ir"]),
]

HTML_MARKERS = [
    "--html",
    "--html-dir",
    "--html-layout",
    "--theme",
    "--target",
    "--target-layout",
    "--target-profile",
    "--layout-rule",
    "--sitemap",
    "--sitemap-path",
    "--static-dir",
]
NON_HTML_MARKERS = [
    "--out",
    "--no-rag",
    "--rag",
    "--rag-dir",
    "--context",
    "--context-dir",
    "--llms",
    "--llms-path",
    "--rss",
    "--rss-path",
]

OUTPUT_KINDS = {
    "html": [".boris-stage", ".boris-sitemap-prev"],
    "ir": [".boris-stage"],
    "rag": [".boris-rag-stage", ".boris-rag-next", ".boris-rag-prev"],
    "context": [".boris-context-stage", ".boris-context-prev"],
    "llms": [".boris-llms-stage", ".boris-llms-prev"],
    "rss": [".boris-stage", ".boris-prev"],
    "report-file": [],
    "session-store": [],
}


def run(boris: pathlib.Path, root: pathlib.Path, args: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [str(boris), *args],
        cwd=root,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=30,
    )


def fresh_workspace() -> tuple[tempfile.TemporaryDirectory[str], pathlib.Path]:
    td = tempfile.TemporaryDirectory(prefix="cv-boris-authority-")
    root = pathlib.Path(td.name)
    shutil.copytree(CORPUS, root, dirs_exist_ok=True)
    return td, root


def first_error(cp: subprocess.CompletedProcess[str]) -> str | None:
    for line in (cp.stderr + "\n" + cp.stdout).splitlines():
        if line.startswith(("error:", "boris: error:")):
            return line
    return None


def write_profile(path: pathlib.Path, *, input_value: str | None, output: str, editions: bool = False) -> None:
    profile = {
        "format": "boris-publication-profile",
        "schema_version": 1,
        "site": {"title": "Authority Probe"},
        "targets": [
            {"name": "public", "output": output, "public": True, "theme": "themes/boris"}
        ],
    }
    if input_value is not None:
        profile["input"] = input_value
    if editions:
        profile["editions"] = {"ir": {"output": "ir-out"}}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(profile), encoding="utf-8")


def probe_profile_base(boris: pathlib.Path) -> list[dict]:
    probes = []

    td, root = fresh_workspace()
    with td:
        shutil.copytree(root / "content", root / "profiles/content")
        shutil.copytree(root / "themes", root / "profiles/themes")
        write_profile(root / "profiles/p.json", input_value=None, output="out")
        cp = run(boris, root, ["build", "--profile", "profiles/p.json"])
        if cp.returncode != 0 or not (root / "profiles/out").exists() or (root / "out").exists():
            raise RuntimeError(f"profile default/base probe failed: exit={cp.returncode} {cp.stderr[-800:]}")
        probes.append({
            "id": "profile.default-input-and-output-base",
            "argv": ["build", "--profile", "profiles/p.json"],
            "exit_code": cp.returncode,
            "created": ["profiles/out"],
            "error_line": first_error(cp),
        })

    td, root = fresh_workspace()
    with td:
        shutil.copytree(root / "content", root / "profiles/content")
        shutil.copytree(root / "themes", root / "profiles/themes")
        write_profile(root / "profiles/p.json", input_value=None, output="../out")
        cp = run(boris, root, ["build", "--profile", "profiles/p.json"])
        if cp.returncode == 0 or (root / "out").exists() or (root / "profiles/out").exists():
            raise RuntimeError("profile parent-relative output probe did not capture the pinned lexical-path refusal")
        probes.append({
            "id": "profile.parent-relative-output-refused",
            "argv": ["build", "--profile", "profiles/p.json"],
            "exit_code": cp.returncode,
            "created": [],
            "error_line": first_error(cp),
        })

    td, root = fresh_workspace()
    with td:
        shutil.copytree(root / "content", root / "profiles/override-input")
        shutil.copytree(root / "themes", root / "profiles/themes")
        write_profile(root / "profiles/p.json", input_value="missing-input", output="out")
        cp = run(boris, root, ["build", "--profile", "profiles/p.json", "--input", "override-input"])
        if cp.returncode != 0 or not (root / "profiles/out").exists():
            raise RuntimeError(f"profile input override probe failed: exit={cp.returncode} {cp.stderr[-800:]}")
        probes.append({
            "id": "profile.invocation-input-overrides",
            "argv": ["build", "--profile", "profiles/p.json", "--input", "override-input"],
            "exit_code": cp.returncode,
            "created": ["profiles/out"],
            "error_line": first_error(cp),
        })

    td, root = fresh_workspace()
    with td:
        write_profile(root / "boris.json", input_value="content", output="dist", editions=True)
        cp = run(boris, root, ["build", "--profile", "boris.json"])
        if cp.returncode == 0 or (root / "ir-out").exists():
            raise RuntimeError("profile edition probe did not capture the pinned execution refusal")
        probes.append({
            "id": "profile.edition-execution-refused",
            "argv": ["build", "--profile", "boris.json"],
            "exit_code": cp.returncode,
            "created": [],
            "error_line": first_error(cp),
        })

    td, root = fresh_workspace()
    with td:
        write_profile(root / "boris.json", input_value="content", output="dist")
        profile = json.loads((root / "boris.json").read_text(encoding="utf-8"))
        profile["site"]["url"] = "https://example.com/"
        profile["targets"][0]["sitemap"] = {"path": "feeds/sitemap.xml"}
        (root / "boris.json").write_text(json.dumps(profile), encoding="utf-8")
        cp = run(boris, root, ["build", "--profile", "boris.json"])
        artifact = root / "dist/feeds/sitemap.xml"
        if cp.returncode != 0 or not artifact.exists():
            raise RuntimeError(f"profile nested sitemap probe failed: exit={cp.returncode} {cp.stderr[-800:]}")
        probes.append({
            "id": "profile.target-nested-sitemap-output",
            "argv": ["build", "--profile", "boris.json"],
            "exit_code": cp.returncode,
            "created": ["dist/feeds/sitemap.xml"],
            "error_line": first_error(cp),
        })

    td, root = fresh_workspace()
    with td:
        write_profile(root / "boris.json", input_value="content", output="dist")
        profile = json.loads((root / "boris.json").read_text(encoding="utf-8"))
        profile["targets"][0]["llms"] = {"path": "llms.txt"}
        (root / "boris.json").write_text(json.dumps(profile), encoding="utf-8")
        cp = run(boris, root, ["build", "--profile", "boris.json"])
        if cp.returncode == 0 or (root / "dist/llms.txt").exists():
            raise RuntimeError("profile target llms probe did not capture the pinned execution refusal")
        probes.append({
            "id": "profile.target-llms-execution-refused",
            "argv": ["build", "--profile", "boris.json"],
            "exit_code": cp.returncode,
            "created": [],
            "error_line": first_error(cp),
        })
    return probes


def probe_shape(
    boris: pathlib.Path,
    ident: str,
    argv: list[str],
    present: list[str],
    absent: list[str],
) -> dict:
    td, root = fresh_workspace()
    with td:
        cp = run(boris, root, argv)
        if cp.returncode != 0:
            raise RuntimeError(f"{ident}: exit {cp.returncode}: {cp.stderr[-1000:]}")
        missing = [p for p in present if not (root / p).exists()]
        unexpected = [p for p in absent if (root / p).exists()]
        if missing or unexpected:
            raise RuntimeError(f"{ident}: missing={missing} unexpected={unexpected}")
        return {
            "id": f"cli.{ident}",
            "argv": argv,
            "exit_code": cp.returncode,
            "created": present,
            "error_line": first_error(cp),
        }


def seed(root: pathlib.Path, rel: str, directory: bool) -> None:
    path = root / rel
    if directory:
        path.mkdir(parents=True, exist_ok=True)
        (path / "SENTINEL").write_text("SENTINEL", encoding="utf-8")
    else:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("SENTINEL", encoding="utf-8")


def sentinel_survives(root: pathlib.Path, rel: str, directory: bool) -> bool:
    path = root / rel
    if directory:
        return (path / "SENTINEL").exists()
    return path.exists() and path.read_text(encoding="utf-8", errors="replace") == "SENTINEL"


def probe_transients(
    boris: pathlib.Path,
    ident: str,
    first_argv: list[str],
    second_argv: list[str],
    output: str,
    suffixes: list[str],
    directory_suffixes: set[str],
) -> dict:
    td, root = fresh_workspace()
    with td:
        first = run(boris, root, first_argv)
        if first.returncode != 0:
            raise RuntimeError(f"{ident} first run: {first.stderr[-1000:]}")
        paths = [output + suffix for suffix in suffixes]
        for rel in paths:
            seed(root, rel, rel in directory_suffixes or any(rel.endswith(s) for s in directory_suffixes))
        second = run(boris, root, second_argv)
        if second.returncode != 0:
            raise RuntimeError(f"{ident} second run: {second.stderr[-1000:]}")
        surviving = [
            rel
            for rel in paths
            if sentinel_survives(root, rel, any(rel.endswith(s) for s in directory_suffixes))
        ]
        if surviving:
            raise RuntimeError(f"{ident}: sentinel paths outside pinned write authority survived: {surviving}")
        return {
            "id": f"transient.{ident}",
            "argv": second_argv,
            "exit_code": second.returncode,
            "created": [],
            "deleted_sentinels": paths,
            "surviving_sentinels": [],
            "error_line": first_error(second),
        }


def build_oracle(boris: pathlib.Path) -> dict:
    info_cp = subprocess.run(
        [str(boris), "--build-info"], text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=10
    )
    if info_cp.returncode != 0:
        raise RuntimeError(f"boris --build-info failed: {info_cp.stderr}")
    info = json.loads(info_cp.stdout)

    rss_args = ["--site-url", "https://example.com/", "--rss-title", "Captured", "--rss-description", "Captured"]
    shapes = [
        ("default-html", ["build"], ["dist"], [".boris", "rag", "context", "llms.txt", "rss.xml"]),
        ("html-dir", ["build", "--html-dir", "html-out"], ["html-out"], ["dist"]),
        ("target", ["build", "--target", "public=named-out"], ["named-out"], ["dist"]),
        ("sitemap", ["build", "--sitemap", "--site-url", "https://example.com/"], ["dist", "dist/sitemap.xml"], []),
        ("ir-out", ["build", "--out", "ir-out"], ["ir-out"], ["dist"]),
        ("no-rag", ["build", "--no-rag"], [".boris"], ["dist", "rag"]),
        ("rag", ["build", "--rag"], ["rag"], ["dist"]),
        ("rag-dir", ["build", "--rag-dir", "rag-out"], ["rag-out"], ["dist", "rag"]),
        ("context", ["build", "--context"], ["context"], ["dist"]),
        ("context-dir", ["build", "--context-dir", "context-out"], ["context-out"], ["dist", "context"]),
        ("llms", ["build", "--llms"], ["llms.txt"], ["dist"]),
        ("llms-path", ["build", "--llms-path", "docs/llms.txt"], ["docs/llms.txt"], ["dist", "llms.txt"]),
        ("rss", ["build", "--rss", *rss_args], ["rss.xml"], ["dist"]),
        ("rss-path", ["build", "--rss-path", "feed/rss.xml", *rss_args], ["feed/rss.xml"], ["dist", "rss.xml"]),
        ("validate-report", ["validate", "--report", "diagnostics.json"], ["diagnostics.json"], ["dist"]),
    ]
    probes = [probe_shape(boris, *shape) for shape in shapes]
    probes.extend(probe_profile_base(boris))

    probes.extend([
        probe_transients(boris, "html", ["build"], ["build"], "dist", [".boris-stage"], {".boris-stage"}),
        probe_transients(
            boris,
            "html-sitemap-prev",
            ["build", "--sitemap", "--site-url", "https://example.com/"],
            ["build"],
            "dist",
            [".boris-sitemap-prev"],
            set(),
        ),
        probe_transients(boris, "ir", ["build", "--out", ".boris"], ["build", "--out", ".boris"], ".boris", [".boris-stage"], {".boris-stage"}),
        probe_transients(
            boris,
            "rag",
            ["build", "--rag"],
            ["build", "--rag"],
            "rag",
            [".boris-rag-stage", ".boris-rag-next", ".boris-rag-prev"],
            {".boris-rag-stage", ".boris-rag-next", ".boris-rag-prev"},
        ),
        probe_transients(
            boris,
            "context",
            ["build", "--context"],
            ["build", "--context"],
            "context",
            [".boris-context-stage", ".boris-context-prev"],
            {".boris-context-stage", ".boris-context-prev"},
        ),
        probe_transients(
            boris,
            "llms",
            ["build", "--llms"],
            ["build", "--llms"],
            "llms.txt",
            [".boris-llms-stage", ".boris-llms-prev"],
            set(),
        ),
        probe_transients(
            boris,
            "rss",
            ["build", "--rss", *rss_args],
            ["build", "--rss", *rss_args],
            "rss.xml",
            [".boris-stage", ".boris-prev"],
            set(),
        ),
    ])

    evidence = {
        "html": ["transient.html", "transient.html-sitemap-prev"],
        "ir": ["transient.ir"],
        "rag": ["transient.rag"],
        "context": ["transient.context"],
        "llms": ["transient.llms"],
        "rss": ["transient.rss"],
        "report-file": ["cli.validate-report"],
        "session-store": [],
    }
    return {
        "format": "cv-boris-authority-oracle",
        "schema_version": 1,
        "engine": {"version": info["version"], "vcs_revision": info["vcsRevision"]},
        "generator": "scripts/capture-authority-oracle.py",
        "notes": [
            "Generated by black-box runs of pinned Boris over fixtures/corpus-src/happy; do not hand-edit.",
            "Capture Vector uses this as a conservative write-candidate oracle. Boris remains responsible for CLI legality, target overlap validation, layout/theme input protection, and artifact placement semantics.",
            "The marker lists are capture evidence for mode classification. Capture Vector protects explicit write candidates directly and protects the default HTML root only when no output-selecting candidate suppresses it; malformed combinations remain Boris usage errors.",
            "--sitemap-path is target-root-relative in Boris and is therefore not a direct workspace output flag. Its containing HTML target root is the Capture Vector authority surface.",
            "Report/session paths are deliberately conservative because Boris permits some of them outside the workspace; Capture Vector's workspace authority is stricter for verbs it spawns.",
        ],
        "cli": {
            "input_flag": "--input",
            "profile_flag": "--profile",
            "output_flags": [
                {"flag": flag, "kind": kind, "evidence": evidence_list}
                for flag, kind, evidence_list in OUTPUT_FLAGS
            ],
            "assignment_output_flags": [
                {"flag": "--target", "kind": "html", "evidence": ["cli.target"]}
            ],
            "boolean_outputs": [
                {"flag": flag, "output": output, "kind": kind, "evidence": evidence_list}
                for flag, output, kind, evidence_list in BOOLEAN_OUTPUTS
            ],
            "html_markers": HTML_MARKERS,
            "non_html_markers": NON_HTML_MARKERS,
        },
        "output_kinds": [
            {"kind": kind, "transient_suffixes": suffixes, "evidence": evidence.get(kind, [])}
            for kind, suffixes in OUTPUT_KINDS.items()
        ],
        "profile": {
            "relative_base": "profile-file-parent",
            "default_input": "content",
            "invocation_input_overrides_profile": True,
            "target_nested_artifacts": ["sitemap.path", "rss.path", "llms.path"],
            "edition_outputs": ["editions.ir.output", "editions.rag.output", "editions.context.output"],
            "evidence": [
                "profile.default-input-and-output-base",
                "profile.parent-relative-output-refused",
                "profile.invocation-input-overrides",
                "profile.edition-execution-refused",
                "profile.target-nested-sitemap-output",
                "profile.target-llms-execution-refused",
            ],
        },
        "probes": probes,
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--boris", type=pathlib.Path, default=DEFAULT_BORIS)
    parser.add_argument("--out", type=pathlib.Path, default=OUT)
    args = parser.parse_args()
    if not args.boris.exists():
        print(f"pinned Boris binary not found: {args.boris}", file=sys.stderr)
        return 2
    oracle = build_oracle(args.boris)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(oracle, indent=2, sort_keys=False) + "\n", encoding="utf-8")
    print(f"captured {args.out} for {oracle['engine']['version']} ({oracle['engine']['vcs_revision']})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
