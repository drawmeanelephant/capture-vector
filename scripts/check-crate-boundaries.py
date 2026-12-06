#!/usr/bin/env python3
"""Enforce the ratified crate dependency DAG and pure-contract source rules."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BEGIN = "<!-- crate-boundaries:begin -->"
END = "<!-- crate-boundaries:end -->"

CRATE_ORDER = (
    "cv-core",
    "cv-contracts",
    "cv-fixtures",
    "cv-engine",
    "cv-store",
    "cv-rules",
    "cv-ledger",
    "cv-publish",
    "cv-notes",
    "cv-model",
    "cv-widgets",
    "cv-ui-editor",
    "cv-app",
    "xtask",
)

# The architecture document carries a machine-checked rendering of these two
# tables. An edge is architectural no matter which feature activates it, so
# optional normal dependencies count as production edges.
PRODUCTION_EDGES: dict[str, frozenset[str]] = {
    "cv-core": frozenset(),
    "cv-contracts": frozenset(),
    "cv-fixtures": frozenset({"cv-contracts", "cv-core"}),
    "cv-engine": frozenset({"cv-contracts", "cv-core", "cv-store"}),
    "cv-store": frozenset({"cv-core"}),
    "cv-rules": frozenset({"cv-core"}),
    "cv-ledger": frozenset({"cv-contracts", "cv-core", "cv-store"}),
    "cv-publish": frozenset({"cv-contracts", "cv-core", "cv-ledger", "cv-store"}),
    "cv-notes": frozenset({"cv-contracts", "cv-core", "cv-store"}),
    "cv-model": frozenset({"cv-contracts", "cv-core", "cv-notes", "cv-rules"}),
    "cv-widgets": frozenset({"cv-core", "cv-model", "cv-ui-editor"}),
    "cv-ui-editor": frozenset({"cv-core", "cv-store"}),
    "cv-app": frozenset(
        {
            "cv-contracts",
            "cv-core",
            "cv-engine",
            "cv-fixtures",
            "cv-ledger",
            "cv-model",
            "cv-notes",
            "cv-publish",
            "cv-rules",
            "cv-store",
            "cv-ui-editor",
            "cv-widgets",
        }
    ),
    "xtask": frozenset({"cv-core", "cv-engine"}),
}

# Dev-only integration edges. A dev-dependency on a crate already allowed in
# production is not a new architectural edge and is intentionally ignored.
DEV_ONLY_EDGES: dict[str, frozenset[str]] = {
    "cv-engine": frozenset({"cv-fixtures"}),
    "cv-ledger": frozenset({"cv-fixtures"}),
    "cv-model": frozenset({"cv-fixtures"}),
    "cv-notes": frozenset({"cv-engine", "cv-fixtures"}),
    "cv-publish": frozenset({"cv-fixtures", "cv-rules"}),
    "cv-store": frozenset({"cv-fixtures"}),
    "cv-ui-editor": frozenset({"cv-fixtures"}),
    "cv-widgets": frozenset({"cv-fixtures"}),
}

PURE_CRATES = ("cv-core", "cv-contracts")
PURE_EXTERNAL_ALLOWED: dict[str, frozenset[str]] = {
    "cv-core": frozenset({"serde", "serde_json", "thiserror"}),
    "cv-contracts": frozenset({"serde", "serde_json"}),
}
RUNE_FIREWALL = frozenset({"rune", "rune-kit"})
ASYNC_RUNTIMES = frozenset({"tokio", "async-std"})

EDGE_REMOVE_FIX = (
    "remove the edge from the crate manifest, or ratify it by updating "
    "spec/architecture.md and scripts/check-crate-boundaries.py in the same PR; "
    "lane integration belongs behind cv-core/cv-contracts ports"
)
EDGE_RESTORE_FIX = (
    "restore the manifest edge, or remove the ratified edge from "
    "spec/architecture.md and scripts/check-crate-boundaries.py in the same PR"
)
PURE_DEP_FIX = (
    "keep the contract crates pure; move effectful code behind cv-core ports "
    "implemented by cv-engine/cv-store, and ratify any new pure data dependency "
    "in the boundary table"
)
RUNE_FIX = (
    "move rune contact into cv-widgets, or ratify a new UI firewall boundary in "
    "spec/architecture.md before changing the manifest"
)
ASYNC_FIX = (
    "keep the synchronous/channel-sink port model; remove the async runtime "
    "rather than hiding it in a lane crate"
)

SOURCE_FIXES = {
    "filesystem": "keep filesystem access behind cv-core ports; implement it in cv-store or cv-engine instead",
    "I/O": "keep I/O behind cv-core ports; pass bytes or values into the pure contract crate instead",
    "process": "keep process control in cv-engine; expose only capability-honest cv-core port types here",
    "thread": "keep worker threads in an implementation crate; pure contracts may use sync/channel vocabulary only",
    "network": "keep network access in the owning lane implementation behind a cv-core port",
    "UI": "keep UI toolkit contact in cv-widgets; pure contracts carry data, not widgets or GPU types",
    "async": "keep contracts synchronous/channel-sink; adapt async work in an implementation crate if ever needed",
    "platform-system": "keep OS-specific APIs in cv-engine/cv-store behind portable cv-core contracts",
}

SOURCE_RULES = tuple(
    (category, re.compile(pattern))
    for category, pattern in (
        ("filesystem", r"\bstd\s*::\s*fs\b"),
        ("filesystem", r"\bstd\s*::\s*path\b"),
        ("filesystem", r"\b(?:include_str|include_bytes)\s*!"),
        ("I/O", r"\bstd\s*::\s*io\b"),
        ("process", r"\bstd\s*::\s*process\b"),
        ("process", r"\bstd\s*::\s*env\b"),
        ("thread", r"\bstd\s*::\s*thread\b"),
        ("network", r"\bstd\s*::\s*net\b"),
        ("UI", r"\b(?:rune|rune_kit|winit|wgpu|accesskit)\s*::"),
        ("UI", r"\buse\s+(?:rune|rune_kit|winit|wgpu|accesskit)\b"),
        ("async", r"\basync\b"),
        ("async", r"\.\s*await\b"),
        ("async", r"\b(?:tokio|async_std)\s*::"),
        ("platform-system", r"\bstd\s*::\s*os\b"),
    )
)

STD_ROOT_CATEGORIES = {
    "fs": "filesystem",
    "path": "filesystem",
    "io": "I/O",
    "process": "process",
    "env": "process",
    "thread": "thread",
    "net": "network",
    "os": "platform-system",
}


@dataclass(frozen=True)
class Violation:
    check: str
    location: str
    message: str
    fix: str

    def render(self) -> str:
        return (
            f"{self.check}: {self.location}: {self.message}\n"
            f"  approved fix: {self.fix}"
        )


def rel_path(path: str | Path, root: Path) -> str:
    p = Path(path)
    try:
        return p.resolve().relative_to(root.resolve()).as_posix()
    except (OSError, ValueError):
        return p.as_posix()


def metadata(root: Path) -> dict:
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(out.stdout)


def fmt_edges(edges: frozenset[str]) -> str:
    if not edges:
        return "none"
    return ", ".join(f"`{edge}`" for edge in sorted(edges))


def architecture_inner() -> str:
    lines = [
        "### Machine-checked dependency edges",
        "",
        "`scripts/check-crate-boundaries.py` compares this table with `cargo",
        "metadata --no-deps`; change the table, the checker, and the manifests",
        "together. `cv-store` owns the confined-path and workspace-mutation",
        "primitives: the mutation lock is `.cv` evidence state, and confined",
        "resolution is the shared write discipline for workspace evidence and",
        "content. `cv-engine` depending on `cv-store` for those primitives is",
        "therefore a ratified edge; it does not weaken the rule that only",
        "`cv-engine` spawns processes. Do not extract a shared filesystem crate",
        "while consumers need only these workspace-confined content/evidence",
        "operations; revisit if non-workspace filesystem consumers appear.",
        "",
        "Production in-workspace edges (normal dependencies, optional included):",
        "",
        "| Crate | Allowed in-workspace dependencies |",
        "|---|---|",
    ]
    for crate in CRATE_ORDER:
        lines.append(f"| `{crate}` | {fmt_edges(PRODUCTION_EDGES[crate])} |")
    lines.extend(
        [
            "",
            "Development-only in-workspace edges (`dev-dependencies`; an edge already",
            "allowed in production is not repeated, and rows not listed have none):",
            "",
            "| Crate | Additional development dependencies |",
            "|---|---|",
        ]
    )
    for crate in CRATE_ORDER:
        extra = DEV_ONLY_EDGES.get(crate, frozenset())
        if extra:
            lines.append(f"| `{crate}` | {fmt_edges(extra)} |")
    lines.extend(
        [
            "",
            "`cv-core` may use only `serde`, `serde_json`, and `thiserror` as external",
            "production dependencies; `cv-contracts` may use only `serde` and",
            "`serde_json`. Neither crate may use filesystem, process, thread, network,",
            "UI, async, or platform-system APIs in `src/`; integration tests outside",
            "`src/` may read captured fixtures. `rune` and `rune-kit` remain",
            "`cv-widgets`-only, and no workspace crate may declare `tokio` or",
            "`async-std`.",
            "",
        ]
    )
    return "\n".join(lines)


def architecture_block() -> str:
    return f"{BEGIN}\n{architecture_inner()}{END}\n"


def architecture_violations(root: Path) -> list[Violation]:
    path = root / "spec" / "architecture.md"
    text = path.read_text(encoding="utf-8")
    pattern = re.compile(re.escape(BEGIN) + r"\n(.*?)" + re.escape(END), re.DOTALL)
    match = pattern.search(text)
    fix = (
        "update spec/architecture.md and scripts/check-crate-boundaries.py together; "
        "python3 scripts/check-crate-boundaries.py --print-architecture-block prints "
        "the checker's canonical table after the rule change is ratified"
    )
    if match is None:
        return [
            Violation(
                "architecture-agreement",
                "spec/architecture.md",
                "missing the crate-boundaries machine-checked block",
                fix,
            )
        ]
    if match.group(1) != architecture_inner():
        return [
            Violation(
                "architecture-agreement",
                "spec/architecture.md",
                "crate-boundaries block disagrees with scripts/check-crate-boundaries.py",
                fix,
            )
        ]
    return []


def manifest_location(pkg: dict, root: Path) -> str:
    return rel_path(pkg.get("manifest_path", "<unknown manifest>"), root)


def dependency_cycle_violations(
    edges: dict[str, frozenset[str]] | None = None,
) -> list[Violation]:
    """Reject a ratified production graph that is not a DAG."""
    graph = edges or PRODUCTION_EDGES
    permanent: set[str] = set()

    def visit(node: str, path: list[str]) -> list[str] | None:
        if node in path:
            return path[path.index(node) :] + [node]
        if node in permanent:
            return None
        for target in sorted(graph.get(node, frozenset())):
            cycle = visit(target, path + [node])
            if cycle:
                return cycle
        permanent.add(node)
        return None

    ordered = sorted(graph, key=lambda name: (CRATE_ORDER.index(name) if name in CRATE_ORDER else len(CRATE_ORDER), name))
    for node in ordered:
        cycle = visit(node, [])
        if cycle:
            return [
                Violation(
                    "crate-dag",
                    "spec/architecture.md",
                    "ratified production dependency edges form a cycle: " + " -> ".join(cycle),
                    "break the cycle by moving the shared vocabulary into cv-core/cv-contracts or by removing one lane implementation edge",
                )
            ]
    return []


def dependency_violations(meta: dict, root: Path) -> list[Violation]:
    violations: list[Violation] = dependency_cycle_violations()
    members = set(meta.get("workspace_members", []))
    packages = {
        pkg["name"]: pkg for pkg in meta.get("packages", []) if pkg.get("id") in members
    }
    workspace_names = set(packages)

    def is_in_repo_crate_dependency(dep: dict) -> bool:
        if dep["name"] in workspace_names:
            return True
        raw_path = dep.get("path")
        if not raw_path:
            return False
        try:
            dep_path = Path(raw_path).resolve()
        except OSError:
            return False
        for base in (root / "crates", root / "xtask"):
            try:
                dep_path.relative_to(base.resolve())
            except (OSError, ValueError):
                continue
            return True
        return False

    expected = set(CRATE_ORDER)
    for name in sorted(expected - workspace_names):
        violations.append(
            Violation(
                "crate-dag",
                "Cargo.toml",
                f"ratified workspace crate {name} is missing",
                EDGE_RESTORE_FIX,
            )
        )
    for name in sorted(workspace_names - expected):
        violations.append(
            Violation(
                "crate-dag",
                manifest_location(packages[name], root),
                f"workspace crate {name} has no ratified boundary row",
                "ratify the crate in spec/architecture.md and scripts/check-crate-boundaries.py, or remove it from the workspace",
            )
        )

    def edge_finding(kind: str, pkg: dict, dep: str, missing: bool) -> Violation:
        name = pkg["name"]
        direction = "missing ratified" if missing else "unexpected"
        return Violation(
            "crate-dag",
            manifest_location(pkg, root),
            f"{direction} {kind} dependency edge {name} -> {dep}",
            EDGE_RESTORE_FIX if missing else EDGE_REMOVE_FIX,
        )

    for name in CRATE_ORDER:
        pkg = packages.get(name)
        if pkg is None:
            continue
        by_kind: dict[str, set[str]] = {"normal": set(), "dev": set(), "build": set()}
        external_by_kind: dict[str, set[str]] = {
            "normal": set(),
            "dev": set(),
            "build": set(),
        }
        for dep in pkg.get("dependencies", []):
            dep_name = dep["name"]
            kind = dep.get("kind") or "normal"
            if is_in_repo_crate_dependency(dep):
                by_kind.setdefault(kind, set()).add(dep_name)
            else:
                external_by_kind.setdefault(kind, set()).add(dep_name)
                if dep_name in RUNE_FIREWALL and name != "cv-widgets":
                    violations.append(
                        Violation(
                            "rune-firewall",
                            manifest_location(pkg, root),
                            f"rune dependency edge {name} -> {dep_name} crosses the cv-widgets firewall",
                            RUNE_FIX,
                        )
                    )
                if dep_name in ASYNC_RUNTIMES:
                    violations.append(
                        Violation(
                            "async-firewall",
                            manifest_location(pkg, root),
                            f"async runtime dependency edge {name} -> {dep_name}",
                            ASYNC_FIX,
                        )
                    )

        want_normal = PRODUCTION_EDGES[name]
        got_normal = by_kind["normal"]
        for dep in sorted(got_normal - want_normal):
            violations.append(edge_finding("production", pkg, dep, missing=False))
        for dep in sorted(want_normal - got_normal):
            violations.append(edge_finding("production", pkg, dep, missing=True))

        want_dev = DEV_ONLY_EDGES.get(name, frozenset())
        got_dev = by_kind["dev"] - want_normal
        for dep in sorted(got_dev - want_dev):
            violations.append(edge_finding("development", pkg, dep, missing=False))
        for dep in sorted(want_dev - got_dev):
            violations.append(edge_finding("development", pkg, dep, missing=True))

        for dep in sorted(by_kind["build"]):
            violations.append(
                Violation(
                    "crate-dag",
                    manifest_location(pkg, root),
                    f"unexpected build dependency edge {name} -> {dep}",
                    EDGE_REMOVE_FIX,
                )
            )

        if name in PURE_CRATES:
            allowed = PURE_EXTERNAL_ALLOWED[name]
            for dep in sorted(external_by_kind["normal"] - allowed):
                violations.append(
                    Violation(
                        "pure-manifest",
                        manifest_location(pkg, root),
                        f"pure crate {name} declares external production dependency {dep}",
                        PURE_DEP_FIX,
                    )
                )
            for dep in sorted(external_by_kind["build"]):
                violations.append(
                    Violation(
                        "pure-manifest",
                        manifest_location(pkg, root),
                        f"pure crate {name} declares build dependency {dep}",
                        PURE_DEP_FIX,
                    )
                )

    return violations


def blank_range(chars: list[str], start: int, end: int) -> None:
    for index in range(start, min(end, len(chars))):
        if chars[index] not in "\r\n":
            chars[index] = " "


def raw_string_end(text: str, start: int) -> int | None:
    for prefix in ("br", "cr", "r"):
        if not text.startswith(prefix, start):
            continue
        index = start + len(prefix)
        hashes = 0
        while index < len(text) and text[index] == "#":
            hashes += 1
            index += 1
        if index >= len(text) or text[index] != '"':
            continue
        terminator = '"' + "#" * hashes
        end = text.find(terminator, index + 1)
        return len(text) if end == -1 else end + len(terminator)
    return None


def strip_rust_noncode(text: str) -> str:
    """Blank comments and string literals while preserving byte/line positions."""
    chars = list(text)
    index = 0
    while index < len(text):
        if text.startswith("//", index):
            end = text.find("\n", index)
            end = len(text) if end == -1 else end
            blank_range(chars, index, end)
            index = end
            continue
        if text.startswith("/*", index):
            depth = 1
            end = index + 2
            while end < len(text) and depth:
                if text.startswith("/*", end):
                    depth += 1
                    end += 2
                elif text.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
            blank_range(chars, index, end)
            index = end
            continue
        raw_end = raw_string_end(text, index)
        if raw_end is not None:
            blank_range(chars, index, raw_end)
            index = raw_end
            continue
        if text[index] == '"':
            end = index + 1
            while end < len(text):
                if text[end] == "\\":
                    end += 2
                    continue
                if text[end] == '"':
                    end += 1
                    break
                end += 1
            blank_range(chars, index, end)
            index = end
            continue
        index += 1
    return "".join(chars)


def line_col(text: str, offset: int) -> tuple[int, int]:
    line = text.count("\n", 0, offset) + 1
    return line, offset - text.rfind("\n", 0, offset)


def split_use_roots(rest: str) -> list[tuple[str, int]]:
    """Return root module identifiers after `std::` in a use tree."""
    stripped = rest.strip()
    leading_ws = len(rest) - len(rest.lstrip())
    if not stripped.startswith("{"):
        # Unbraced paths are already covered by the direct std::<module> scan.
        return []

    brace_at = rest.find("{", leading_ws)
    depth = 0
    close = -1
    for index in range(brace_at, len(rest)):
        if rest[index] == "{":
            depth += 1
        elif rest[index] == "}":
            depth -= 1
            if depth == 0:
                close = index
                break
    if close == -1:
        return []

    inner = rest[brace_at + 1 : close]
    roots: list[tuple[str, int]] = []
    part_start = 0
    depth = 0
    parts: list[tuple[int, int]] = []
    for index, char in enumerate(inner):
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
        elif char == "," and depth == 0:
            parts.append((part_start, index))
            part_start = index + 1
    parts.append((part_start, len(inner)))

    for start, end in parts:
        part = inner[start:end]
        match = re.match(r"\s*([A-Za-z_][A-Za-z0-9_]*)", part)
        if match:
            roots.append((match.group(1), brace_at + 1 + start + match.start(1)))
    return roots


def source_violations_in_text(crate: str, path: Path, root: Path, text: str) -> list[Violation]:
    stripped = strip_rust_noncode(text)
    violations: list[Violation] = []
    seen: set[tuple[str, int]] = set()
    rel = rel_path(path, root)

    def add(category: str, offset: int, snippet: str) -> None:
        key = (category, offset)
        if key in seen:
            return
        seen.add(key)
        line, col = line_col(stripped, offset)
        violations.append(
            Violation(
                "pure-source",
                f"{rel}:{line}:{col}",
                f"{crate} uses forbidden {category} API `{snippet}` in pure contract source",
                SOURCE_FIXES[category],
            )
        )

    for category, pattern in SOURCE_RULES:
        for match in pattern.finditer(stripped):
            add(category, match.start(), match.group(0).strip())

    for use_match in re.finditer(r"\buse\s+std\s*::\s*([^;]+);", stripped, re.DOTALL):
        rest = use_match.group(1)
        for module, offset in split_use_roots(rest):
            category = STD_ROOT_CATEGORIES.get(module)
            if category:
                add(category, use_match.start(1) + offset, f"std::{module}")

    return violations


def source_violations(root: Path) -> list[Violation]:
    violations: list[Violation] = []
    for crate in PURE_CRATES:
        src = root / "crates" / crate / "src"
        if not src.exists():
            violations.append(
                Violation(
                    "pure-source",
                    rel_path(src, root),
                    f"pure crate {crate} is missing its src directory",
                    PURE_DEP_FIX,
                )
            )
            continue
        for path in sorted(src.rglob("*.rs")):
            violations.extend(
                source_violations_in_text(
                    crate, path, root, path.read_text(encoding="utf-8", errors="replace")
                )
            )
    return violations


def run(root: Path) -> list[Violation]:
    violations = architecture_violations(root)
    meta = metadata(root)
    violations.extend(dependency_violations(meta, root))
    violations.extend(source_violations(root))
    return violations


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--print-architecture-block",
        action="store_true",
        help="print the canonical spec/architecture.md crate-boundaries block",
    )
    args = parser.parse_args(argv)
    if args.print_architecture_block:
        print(architecture_block(), end="")
        return 0

    violations = run(ROOT)
    if not violations:
        print("crate-boundaries: ok (architecture, manifests, and pure sources agree)")
        return 0

    for violation in violations:
        print(violation.render(), file=sys.stderr)
    print(f"crate-boundaries: {len(violations)} violation(s)", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
