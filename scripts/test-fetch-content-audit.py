#!/usr/bin/env python3
"""Regression tests for scripts/fetch-content-audit.sh."""

from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "fetch-content-audit.sh"
MANIFEST = ROOT / "fixtures" / "MANIFEST.toml"


def content_audit_section(text: str) -> re.Match[str]:
    section = re.search(r"(?ms)^\[content_audit\]\n(.*?)(?=^\[|\Z)", text)
    if section is None:
        raise AssertionError("MANIFEST.toml missing [content_audit]")
    return section


def pin(key: str) -> str:
    text = MANIFEST.read_text()
    section = content_audit_section(text)
    match = re.search(rf'^{re.escape(key)} = "([^"]+)"', section.group(1), re.MULTILINE)
    if match is None:
        raise AssertionError(f"MANIFEST.toml content-audit pin missing {key}")
    return match.group(1)


def replace_in_content_audit(text: str, old: str, new: str) -> str:
    section = content_audit_section(text)
    updated = section.group(1).replace(old, new, 1)
    if updated == section.group(1):
        raise AssertionError(f"content-audit pin text missing {old}")
    return text[: section.start(1)] + updated + text[section.end(1) :]


REPO = pin("repo")
COMMIT = pin("commit")
TOOL_ID = pin("tool_id")
IMPLEMENTATION_VERSION = pin("implementation_version")
BUILD_INFO_FORMAT = pin("build_info_format")
BUILD_INFO_SCHEMA_VERSION = pin("build_info_schema_version")
BORIS_GRAMMAR_PIN = pin("boris_grammar_pin")
ZIG_SERIES = pin("zig_series")
ZIG_VERSION = pin("zig_version")
SEMVER_NUMBER = r"(?:0|[1-9]\d*)"
SERIES_RE = rf"^{SEMVER_NUMBER}\.{SEMVER_NUMBER}$"
RELEASE_RE = rf"^{SEMVER_NUMBER}\.{SEMVER_NUMBER}\.{SEMVER_NUMBER}$"


def build_info(revision: str = COMMIT) -> str:
    return json.dumps(
        {
            "format": BUILD_INFO_FORMAT,
            "schemaVersion": BUILD_INFO_SCHEMA_VERSION,
            "version": TOOL_ID,
            "vcsRevision": revision,
        }
    )


def write_executable(path: Path, contents: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(contents)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


def install_fake_git(bin_dir: Path) -> None:
    write_executable(
        bin_dir / "git",
        f"""#!/bin/sh
dir=
if [ "$1" = "-C" ]; then
  dir=$2
  shift 2
fi
cmd=$1
shift
case "$cmd" in
clone)
  mkdir -p "$3/.git" || exit 1
  ;;
fetch|checkout)
  exit 0
  ;;
status)
  if [ -n "${{FAKE_GIT_STATUS:-}}" ]; then
    printf '%s\n' "$FAKE_GIT_STATUS"
  fi
  ;;
rev-parse)
  case "$1" in
  --git-dir)
    if [ -n "$dir" ] && [ -d "$dir/.git" ]; then
      printf '%s\\n' "$dir/.git"
    else
      exit 1
    fi
    ;;
  HEAD)
    printf '%s\\n' "${{FAKE_GIT_HEAD:-{COMMIT}}}"
    ;;
  *)
    exit 1
    ;;
  esac
  ;;
*)
  echo "fake git: unexpected $cmd $*" >&2
  exit 1
  ;;
esac
""",
    )


def install_fake_zig(
    path: Path,
    version: str,
    log: Path,
    *,
    tool_id: str = TOOL_ID,
    build_info_revision: str = COMMIT,
) -> None:
    info = build_info(build_info_revision)
    if "'" in version or "'" in tool_id or "'" in info:
        raise AssertionError("test fixture does not quote single quotes")
    write_executable(
        path,
        f"""#!/bin/sh
printf '%s\\n' "$*" >> {shlex.quote(str(log))}
if [ "$1" = version ]; then
  echo '{version}'
  exit 0
fi
if [ "$1" = build ]; then
  mkdir -p zig-out/bin || exit 1
  cat > zig-out/bin/boris-content-audit <<'AUDIT_EOF'
#!/bin/sh
if [ "$1" = --version ]; then
  echo '{tool_id}'
  exit 0
fi
if [ "$1" = --build-info ]; then
  echo '{info}'
  exit 0
fi
exit 1
AUDIT_EOF
  chmod +x zig-out/bin/boris-content-audit || exit 1
  exit 0
fi
exit 1
""",
    )


def install_fake_uname(bin_dir: Path, system: str) -> None:
    write_executable(
        bin_dir / "uname",
        f"""#!/bin/sh
printf '%s\\n' {shlex.quote(system)}
""",
    )


def prepare(tmp: Path) -> tuple[Path, Path]:
    root = tmp / "repo"
    (root / "scripts").mkdir(parents=True)
    (root / "fixtures").mkdir()
    shutil.copy2(SCRIPT, root / "scripts" / SCRIPT.name)
    shutil.copy2(MANIFEST, root / "fixtures" / MANIFEST.name)
    bin_dir = tmp / "bin"
    bin_dir.mkdir()
    install_fake_git(bin_dir)
    return root, bin_dir


def git(root: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
    )


def commit_all(root: Path, message: str) -> str:
    git(root, "add", ".")
    git(
        root,
        "-c",
        "user.name=Capture Vector Test",
        "-c",
        "user.email=capture-vector-test@example.invalid",
        "commit",
        "-q",
        "-m",
        message,
    )
    return git(root, "rev-parse", "HEAD").stdout.strip()


def make_upstream(tmp: Path) -> tuple[Path, str]:
    upstream = tmp / "upstream"
    upstream.mkdir()
    git(upstream, "init", "-q")
    (upstream / "build.zig").write_text("// upstream build definition\n")
    (upstream / "tool.zig").write_text("// upstream tool source\n")
    return upstream, commit_all(upstream, "upstream pinned tool")


def pin_manifest_to(root: Path, repo: Path, commit: str) -> None:
    manifest = root / "fixtures" / MANIFEST.name
    text = manifest.read_text()
    text = replace_in_content_audit(text, f'repo = "{REPO}"', f'repo = "{repo}"')
    text = replace_in_content_audit(text, f'commit = "{COMMIT}"', f'commit = "{commit}"')
    manifest.write_text(text)


def use_real_git(bin_dir: Path) -> None:
    if shutil.which("git") is None:
        raise unittest.SkipTest("git is required for checkout-safety regressions")
    (bin_dir / "git").unlink()


def run_direct(
    root: Path,
    bin_dir: Path,
    zig_value: str,
    env_overrides: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env.update(env_overrides or {})
    env["PATH"] = str(bin_dir) + os.pathsep + env.get("PATH", "")
    command = f"ZIG={shlex.quote(zig_value)} ./scripts/fetch-content-audit.sh"
    return subprocess.run(
        ["bash", "-c", command],
        cwd=root,
        env=env,
        capture_output=True,
        text=True,
    )


def assert_refused_before_build(
    test_case: unittest.TestCase,
    root: Path,
    log: Path,
    result: subprocess.CompletedProcess[str],
) -> None:
    test_case.assertNotEqual(result.returncode, 0)
    test_case.assertIn("unsupported", result.stderr)
    test_case.assertIn(ZIG_SERIES + ".x", result.stderr)
    test_case.assertEqual(log.read_text().splitlines(), ["version"])
    test_case.assertFalse((root / "vendor" / "boris-content-audit").exists())


class ManifestPinTests(unittest.TestCase):
    def test_zig_series_is_the_zig_compiler_major_minor_series_recorded_in_the_tool_pin(self) -> None:
        self.assertRegex(ZIG_SERIES, SERIES_RE)
        self.assertRegex(ZIG_VERSION, RELEASE_RE)
        major, minor, _patch = ZIG_VERSION.split(".", 2)
        self.assertEqual(f"{major}.{minor}", ZIG_SERIES)

    def test_content_audit_pin_records_identity_provenance_and_grammar_evidence(self) -> None:
        self.assertEqual(REPO, "https://github.com/drawmeanelephant/boris-content-audit")
        self.assertRegex(COMMIT, r"^[0-9a-f]{40}$")
        self.assertEqual(TOOL_ID, f"boris-content-audit/{IMPLEMENTATION_VERSION}")
        self.assertEqual(BUILD_INFO_FORMAT, "boris-content-audit-build-info")
        self.assertEqual(BUILD_INFO_SCHEMA_VERSION, "1")
        self.assertRegex(BORIS_GRAMMAR_PIN, r"^v\d{4}\.\d{2}\.\d+$")


@unittest.skipIf(os.name == "nt", "the fake Zig compiler and git are POSIX shell executables")
class FetchContentAuditScriptTests(unittest.TestCase):
    def test_inline_zig_override_reaches_directly_executed_script_on_posix(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            default_log = tmp / "default-zig.log"
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(bin_dir / "zig", ZIG_VERSION, default_log)
            install_fake_zig(custom_zig, ZIG_SERIES + ".0", custom_log)

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                custom_log.read_text().splitlines(),
                ["version", f"build --release=safe -Dvcs-revision={COMMIT}"],
            )
            self.assertFalse(default_log.exists())

    def test_schema_one_pin_without_zig_series_derives_the_zig_compiler_series(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            manifest = root / "fixtures" / MANIFEST.name
            text = manifest.read_text()
            without_series = replace_in_content_audit(
                text,
                f'zig_series = "{ZIG_SERIES}"\n',
                "",
            )
            manifest.write_text(without_series)
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(custom_zig, ZIG_SERIES + ".0", custom_log)

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                custom_log.read_text().splitlines(),
                ["version", f"build --release=safe -Dvcs-revision={COMMIT}"],
            )

    def test_tool_id_that_disagrees_with_implementation_version_is_refused_before_zig(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            manifest = root / "fixtures" / MANIFEST.name
            text = manifest.read_text()
            inconsistent = replace_in_content_audit(
                text,
                f'implementation_version = "{IMPLEMENTATION_VERSION}"',
                'implementation_version = "999.0.0"',
            )
            manifest.write_text(inconsistent)
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(custom_zig, ZIG_VERSION, custom_log)

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("does not match implementation_version", result.stderr)
            self.assertFalse(custom_log.exists())
            self.assertFalse((root / "vendor" / "boris-content-audit").exists())

    def test_zig_outside_the_pinned_series_is_refused_before_build(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            major, minor = ZIG_SERIES.split(".", 1)
            outside_series = f"{major}.{int(minor) + 1}.0"
            install_fake_zig(custom_zig, outside_series, custom_log)

            result = run_direct(root, bin_dir, str(custom_zig))

            assert_refused_before_build(self, root, custom_log, result)

    def test_malformed_and_prerelease_zig_versions_are_refused_before_build(self) -> None:
        malformed_versions = [
            ZIG_SERIES + ".0-dev.1+abcdef",
            ZIG_SERIES + ".0-rc.1",
            ZIG_SERIES + ".0+build.5",
            ZIG_SERIES + ".x",
            ZIG_SERIES + ".",
            ZIG_SERIES + ".01",
            ZIG_SERIES,
            ZIG_SERIES + ".0 ",
        ]
        for version in malformed_versions:
            with self.subTest(version=version), tempfile.TemporaryDirectory() as raw_tmp:
                tmp = Path(raw_tmp)
                root, bin_dir = prepare(tmp)
                custom_log = tmp / "custom-zig.log"
                custom_zig = bin_dir / "zig-custom"
                install_fake_zig(custom_zig, version, custom_log)

                result = run_direct(root, bin_dir, str(custom_zig))

                assert_refused_before_build(self, root, custom_log, result)

    def test_relative_zig_path_is_resolved_before_the_build_cd(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            custom_log = tmp / "custom-zig.log"
            relative_zig = "./tools/zig-custom"
            install_fake_zig(root / "tools" / "zig-custom", ZIG_VERSION, custom_log)

            result = run_direct(root, bin_dir, relative_zig)

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                custom_log.read_text().splitlines(),
                ["version", f"build --release=safe -Dvcs-revision={COMMIT}"],
            )

    def test_unsupported_platform_fails_before_zig_or_checkout_work(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            install_fake_uname(bin_dir, "MINGW64_NT-10.0")
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(custom_zig, ZIG_VERSION, custom_log)

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("unsupported platform", result.stderr)
            self.assertIn("macOS and Linux", result.stderr)
            self.assertIn("Windows remains unproven", result.stderr)
            self.assertFalse(custom_log.exists())
            self.assertFalse((root / "vendor" / "boris-content-audit").exists())

    def test_commit_pin_that_is_not_full_lowercase_40hex_is_refused_before_zig(self) -> None:
        bad_commits = [
            "main",
            COMMIT.upper(),
            COMMIT[:-1],
            COMMIT + "0",
            "g" * 40,
        ]
        for bad_commit in bad_commits:
            with self.subTest(commit=bad_commit), tempfile.TemporaryDirectory() as raw_tmp:
                tmp = Path(raw_tmp)
                root, bin_dir = prepare(tmp)
                manifest = root / "fixtures" / MANIFEST.name
                text = manifest.read_text()
                bad_pin = replace_in_content_audit(
                    text,
                    f'commit = "{COMMIT}"',
                    f'commit = "{bad_commit}"',
                )
                manifest.write_text(bad_pin)
                custom_log = tmp / "custom-zig.log"
                custom_zig = bin_dir / "zig-custom"
                install_fake_zig(
                    custom_zig,
                    ZIG_VERSION,
                    custom_log,
                    build_info_revision=bad_commit,
                )

                result = run_direct(root, bin_dir, str(custom_zig))

                self.assertNotEqual(result.returncode, 0)
                self.assertIn("40-character lowercase git commit id", result.stderr)
                self.assertFalse(custom_log.exists())
                self.assertFalse((root / "vendor" / "boris-content-audit").exists())

    def test_checkout_head_mismatch_is_refused_before_build(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(custom_zig, ZIG_VERSION, custom_log)
            wrong_head = "0" * 40
            self.assertNotEqual(wrong_head, COMMIT)

            result = run_direct(
                root,
                bin_dir,
                str(custom_zig),
                env_overrides={"FAKE_GIT_HEAD": wrong_head},
            )

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("checkout HEAD", result.stderr)
            self.assertIn(wrong_head, result.stderr)
            self.assertIn(COMMIT, result.stderr)
            self.assertEqual(custom_log.read_text().splitlines(), ["version"])

    def test_dirty_vendor_checkout_is_refused_before_build(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            use_real_git(bin_dir)
            upstream, upstream_commit = make_upstream(tmp)
            pin_manifest_to(root, upstream, upstream_commit)
            dest = root / "vendor" / "boris-content-audit"
            dest.parent.mkdir()
            subprocess.run(
                ["git", "clone", "-q", str(upstream), str(dest)],
                check=True,
                capture_output=True,
                text=True,
            )
            git(dest, "checkout", "-q", "--detach", upstream_commit)
            (dest / "tool.zig").write_text("// visibly TAMPERED upstream source\n")
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(
                custom_zig,
                ZIG_VERSION,
                custom_log,
                build_info_revision=upstream_commit,
            )

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("dirty vendor/boris-content-audit checkout", result.stderr)
            self.assertEqual(custom_log.read_text().splitlines(), ["version"])
            self.assertEqual(
                git(dest, "rev-parse", "HEAD").stdout.strip(),
                upstream_commit,
            )
            self.assertEqual(
                (dest / "tool.zig").read_text(),
                "// visibly TAMPERED upstream source\n",
            )

    def test_plain_vendor_directory_cannot_escape_into_the_parent_repo(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            use_real_git(bin_dir)
            upstream, upstream_commit = make_upstream(tmp)
            pin_manifest_to(root, upstream, upstream_commit)
            git(root, "init", "-q")
            (root / "parent.txt").write_text("parent repository state\n")
            git(root, "add", "parent.txt")
            git(
                root,
                "-c",
                "user.name=Capture Vector Test",
                "-c",
                "user.email=capture-vector-test@example.invalid",
                "commit",
                "-q",
                "-m",
                "parent state",
            )
            git(root, "remote", "add", "origin", str(upstream))
            parent_head = git(root, "rev-parse", "HEAD").stdout.strip()
            self.assertNotEqual(parent_head, upstream_commit)
            dest = root / "vendor" / "boris-content-audit"
            dest.mkdir(parents=True)
            marker = dest / "ordinary-directory-marker.txt"
            marker.write_text("not a checkout\n")
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(
                custom_zig,
                ZIG_VERSION,
                custom_log,
                build_info_revision=upstream_commit,
            )

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("not a git checkout", result.stderr)
            self.assertEqual(custom_log.read_text().splitlines(), ["version"])
            self.assertEqual(git(root, "rev-parse", "HEAD").stdout.strip(), parent_head)
            self.assertEqual(marker.read_text(), "not a checkout\n")

    def test_version_mismatch_is_refused_after_build(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            install_fake_zig(
                custom_zig,
                ZIG_VERSION,
                custom_log,
                tool_id="boris-content-audit/0.0.0",
            )

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("built boris-content-audit/0.0.0", result.stderr)
            self.assertIn(f"pinned {TOOL_ID}", result.stderr)

    def test_build_info_mismatch_is_refused_after_build(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir = prepare(tmp)
            custom_log = tmp / "custom-zig.log"
            custom_zig = bin_dir / "zig-custom"
            wrong_revision = "f" * 40
            self.assertNotEqual(wrong_revision, COMMIT)
            install_fake_zig(
                custom_zig,
                ZIG_VERSION,
                custom_log,
                build_info_revision=wrong_revision,
            )

            result = run_direct(root, bin_dir, str(custom_zig))

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("--build-info mismatch", result.stderr)


if __name__ == "__main__":
    unittest.main()
