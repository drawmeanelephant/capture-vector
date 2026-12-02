#!/usr/bin/env python3
"""Unit tests for scripts/check-crate-boundaries.py."""

from __future__ import annotations

import copy
import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MODULE_PATH = ROOT / "scripts" / "check-crate-boundaries.py"

spec = importlib.util.spec_from_file_location("crate_boundaries", MODULE_PATH)
if spec is None or spec.loader is None:
    raise RuntimeError(f"cannot load {MODULE_PATH}")
boundaries = importlib.util.module_from_spec(spec)
sys.modules["crate_boundaries"] = boundaries
spec.loader.exec_module(boundaries)


def manifest_path(crate: str) -> str:
    if crate == "xtask":
        return str(ROOT / "xtask" / "Cargo.toml")
    return str(ROOT / "crates" / crate / "Cargo.toml")


def dep(name: str, kind: str = "normal") -> dict:
    return {
        "name": name,
        "kind": None if kind == "normal" else kind,
        "optional": False,
        "features": [],
        "uses_default_features": True,
    }


def package(crate: str, deps: list[dict]) -> dict:
    return {
        "id": f"workspace-member-{crate}",
        "name": crate,
        "manifest_path": manifest_path(crate),
        "dependencies": deps,
    }


def valid_metadata() -> dict:
    packages = []
    for crate in boundaries.CRATE_ORDER:
        deps = [dep(target) for target in sorted(boundaries.PRODUCTION_EDGES[crate])]
        deps.extend(
            dep(target, "dev")
            for target in sorted(boundaries.DEV_ONLY_EDGES.get(crate, frozenset()))
        )
        deps.extend(
            dep(target)
            for target in sorted(boundaries.PURE_EXTERNAL_ALLOWED.get(crate, frozenset()))
        )
        # Feature-altering dev-dependency entries duplicate edges already
        # ratified for production in the real manifests. They are not new
        # architectural edges and must not trip the dev-only table.
        if crate == "cv-app":
            deps.extend([dep("cv-fixtures", "dev"), dep("cv-widgets", "dev")])
        if crate == "cv-notes":
            deps.append(dep("cv-store", "dev"))
        packages.append(package(crate, deps))
    return {
        "workspace_members": [pkg["id"] for pkg in packages],
        "packages": packages,
    }


def package_mut(meta: dict, crate: str) -> dict:
    return next(pkg for pkg in meta["packages"] if pkg["name"] == crate)


def remove_dep(meta: dict, crate: str, target: str, kind: str = "normal") -> None:
    pkg = package_mut(meta, crate)
    want_kind = None if kind == "normal" else kind
    pkg["dependencies"] = [
        d for d in pkg["dependencies"] if not (d["name"] == target and d["kind"] == want_kind)
    ]


def scan_source(core_text: str, contracts_text: str = "") -> list[boundaries.Violation]:
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for crate, text in (("cv-core", core_text), ("cv-contracts", contracts_text)):
            src = root / "crates" / crate / "src"
            src.mkdir(parents=True)
            (src / "lib.rs").write_text(text, encoding="utf-8")
        return boundaries.source_violations(root)


class DependencyBoundaryTests(unittest.TestCase):
    def test_ratified_workspace_edges_pass(self) -> None:
        violations = boundaries.dependency_violations(valid_metadata(), ROOT)
        self.assertEqual([], [v.render() for v in violations])

    def test_new_production_edge_names_manifest_and_fix(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        package_mut(meta, "cv-core")["dependencies"].append(dep("cv-engine"))

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("unexpected production dependency edge cv-core -> cv-engine", rendered)
        self.assertIn("crates/cv-core/Cargo.toml", rendered)
        self.assertIn("approved fix", rendered)
        self.assertIn("spec/architecture.md", rendered)

    def test_missing_ratified_edge_fails(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        remove_dep(meta, "cv-engine", "cv-store")

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("missing ratified production dependency edge cv-engine -> cv-store", rendered)
        self.assertIn("restore the manifest edge", rendered)

    def test_new_dev_only_edge_fails(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        package_mut(meta, "cv-rules")["dependencies"].append(dep("cv-engine", "dev"))

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("unexpected development dependency edge cv-rules -> cv-engine", rendered)

    def test_new_workspace_build_edge_fails(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        package_mut(meta, "cv-widgets")["dependencies"].append(dep("cv-fixtures", "build"))

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("unexpected build dependency edge cv-widgets -> cv-fixtures", rendered)

    def test_pure_crate_external_effect_dependency_fails(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        package_mut(meta, "cv-core")["dependencies"].append(dep("reqwest"))

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("pure crate cv-core declares external production dependency reqwest", rendered)
        self.assertIn("move effectful code behind cv-core ports", rendered)

    def test_rune_dependency_outside_widgets_fails(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        package_mut(meta, "cv-model")["dependencies"].append(dep("rune"))

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("rune dependency edge cv-model -> rune", rendered)
        self.assertIn("move rune contact into cv-widgets", rendered)

    def test_async_runtime_dependency_fails_even_in_dev(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        package_mut(meta, "cv-rules")["dependencies"].append(dep("tokio", "dev"))

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("async runtime dependency edge cv-rules -> tokio", rendered)

    def test_path_dependency_into_crates_counts_as_crate_edge(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        shadow = dep("cv-shadow")
        shadow["path"] = str(ROOT / "crates" / "cv-shadow")
        package_mut(meta, "cv-core")["dependencies"].append(shadow)

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("unexpected production dependency edge cv-core -> cv-shadow", rendered)

    def test_ratified_production_cycle_is_rejected(self) -> None:
        cyclic = dict(boundaries.PRODUCTION_EDGES)
        cyclic["cv-core"] = frozenset({"cv-engine"})

        violations = boundaries.dependency_cycle_violations(cyclic)

        self.assertEqual(1, len(violations))
        self.assertIn("form a cycle", violations[0].message)
        self.assertIn("cv-core -> cv-engine", violations[0].message)

    def test_unratified_workspace_crate_fails(self) -> None:
        meta = copy.deepcopy(valid_metadata())
        meta["packages"].append(package("cv-new-lane", []))
        meta["workspace_members"].append("workspace-member-cv-new-lane")

        violations = boundaries.dependency_violations(meta, ROOT)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("workspace crate cv-new-lane has no ratified boundary row", rendered)


class PureSourceScanTests(unittest.TestCase):
    def test_comments_strings_and_sync_primitives_pass(self) -> None:
        text = '''//! `std::process::Command` ownership remains in cv-engine.
/* std::fs is mentioned only in a comment. */
use std::sync::Arc;
use std::sync::mpsc::channel;

const DOC: &str = "std::fs::read_to_string";
const RAW: &str = r#"std::net::TcpStream"#;
fn uses_sync(_: Arc<()>) { let _ = channel::<usize>(); }
'''

        self.assertEqual([], scan_source(text))

    def test_forbidden_std_api_matrix_is_caught(self) -> None:
        cases = {
            "filesystem": "use std::fs;\n",
            "I/O": "use std::io;\n",
            "process": "use std::process::Command;\n",
            "thread": "fn f() { std::thread::spawn(|| {}); }\n",
            "network": "use std::net::TcpStream;\n",
            "platform-system": "use std::os::unix::fs::MetadataExt;\n",
        }
        for category, text in cases.items():
            with self.subTest(category=category):
                violations = scan_source(text)
                self.assertTrue(
                    any(f"forbidden {category} API" in v.message for v in violations),
                    [v.render() for v in violations],
                )
                self.assertTrue(any("approved fix" in v.render() for v in violations))

    def test_braced_std_imports_are_caught(self) -> None:
        text = "use std::{collections::BTreeMap, fs::{self, File}, process::Command};\n"

        violations = scan_source(text)

        rendered = "\n".join(v.render() for v in violations)
        self.assertIn("forbidden filesystem API `std::fs`", rendered)
        self.assertIn("forbidden process API `std::process`", rendered)
        self.assertNotIn("collections", rendered)

    def test_path_env_include_ui_and_async_are_caught(self) -> None:
        cases = (
            ("filesystem", "use std::path::PathBuf;\n"),
            ("process", "fn f() { let _ = std::env::var_os(\"HOME\"); }\n"),
            ("filesystem", "const X: &str = include_str!(\"x\");\n"),
            ("UI", "use rune::View;\n"),
            ("async", "async fn f() {}\n"),
        )
        for category, text in cases:
            with self.subTest(text=text):
                violations = scan_source(text)
                self.assertTrue(
                    any(f"forbidden {category} API" in v.message for v in violations),
                    [v.render() for v in violations],
                )
                self.assertTrue(
                    any("crates/cv-core/src/lib.rs:1:" in v.location for v in violations),
                    [v.render() for v in violations],
                )

    def test_integration_tests_outside_src_are_not_scanned_as_production_source(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for crate in boundaries.PURE_CRATES:
                src = root / "crates" / crate / "src"
                src.mkdir(parents=True)
                (src / "lib.rs").write_text("", encoding="utf-8")
            tests = root / "crates" / "cv-core" / "tests"
            tests.mkdir()
            (tests / "fixture_decode.rs").write_text("use std::fs;\n", encoding="utf-8")

            self.assertEqual([], boundaries.source_violations(root))


class WiringTests(unittest.TestCase):
    def test_lint_preserves_rune_preflight_then_runs_boundary_check(self) -> None:
        text = (ROOT / "scripts" / "lint.sh").read_text(encoding="utf-8")
        rune_pin = text.index("./scripts/check-rune-pin.sh")
        boundary = text.index("python3 scripts/check-crate-boundaries.py")
        clippy = text.index("cargo clippy")
        self.assertLess(rune_pin, boundary)
        self.assertLess(boundary, clippy)

    def test_ci_runs_boundary_check_beside_existing_firewall_scans(self) -> None:
        text = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        boundary = text.index("crate layer boundaries")
        rune_firewall = text.index("rune firewall")
        process_firewall = text.index("no std::process outside cv-engine")
        self.assertLess(boundary, rune_firewall)
        self.assertLess(rune_firewall, process_firewall)

    def test_hygiene_runs_boundary_script_tests(self) -> None:
        text = (ROOT / "scripts" / "check-hygiene.sh").read_text(encoding="utf-8")
        self.assertIn("python3 scripts/test-crate-boundaries.py", text)


class ArchitectureAgreementTests(unittest.TestCase):
    def test_canonical_block_is_accepted(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            spec_dir = root / "spec"
            spec_dir.mkdir()
            (spec_dir / "architecture.md").write_text(
                "# Architecture\n\n" + boundaries.architecture_block(), encoding="utf-8"
            )

            self.assertEqual([], boundaries.architecture_violations(root))

    def test_block_mismatch_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            spec_dir = root / "spec"
            spec_dir.mkdir()
            (spec_dir / "architecture.md").write_text(
                "# Architecture\n\n"
                + boundaries.architecture_block().replace("`cv-store`", "`cv-model`", 1),
                encoding="utf-8",
            )

            violations = boundaries.architecture_violations(root)

            self.assertEqual(1, len(violations))
            self.assertIn("disagrees", violations[0].message)
            self.assertIn("--print-architecture-block", violations[0].fix)

    def test_canonical_block_ratifies_engine_store_edge(self) -> None:
        block = boundaries.architecture_block()
        self.assertIn("`cv-engine` depending on `cv-store`", block)
        self.assertIn("| `cv-engine` | `cv-contracts`, `cv-core`, `cv-store` |", block)


if __name__ == "__main__":
    unittest.main()
