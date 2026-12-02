#!/usr/bin/env python3
"""Regression tests for the vendored rune pin scripts."""

from __future__ import annotations

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PIN_FILE = ROOT / "rune-pin.toml"
CHECK = ROOT / "scripts" / "check-rune-pin.sh"
FETCH = ROOT / "scripts" / "fetch-rune.sh"
DEV = ROOT / "scripts" / "dev.sh"
TOOLCHAIN = ROOT / "scripts" / "check-toolchain.sh"
RUST_TOOLCHAIN = ROOT / "rust-toolchain.toml"

ZERO_REV = "0" * 40
ONE_REV = "1" * 40


def pin_revision() -> str:
    text = PIN_FILE.read_text(encoding="utf-8")
    matches = re.findall(r'^\s*revision\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if len(matches) != 1:
        raise AssertionError("rune-pin.toml must contain exactly one revision")
    return matches[0]


PIN = pin_revision()


def write_executable(path: Path, contents: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(contents, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


def install_fake_git(bin_dir: Path) -> None:
    write_executable(
        bin_dir / "git",
        """#!/bin/sh
log=${FAKE_GIT_LOG:?}
dir=
if [ "$1" = "-C" ]; then
  dir=$2
  shift 2
fi
cmd=$1
shift
printf '%s' "$cmd" >>"$log"
for arg in "$@"; do printf ' %s' "$arg" >>"$log"; done
printf '\n' >>"$log"
case "$cmd" in
clone)
  dest=
  for arg in "$@"; do dest=$arg; done
  mkdir -p "$dest/.git" || exit 1
  ;;
fetch)
  [ -n "$dir" ] || exit 1
  ;;
checkout)
  rev=
  for arg in "$@"; do
    case "$arg" in
    -q|--force) ;;
    *) rev=$arg ;;
    esac
  done
  [ -n "$dir" ] && [ -n "$rev" ] || exit 1
  printf '%s\n' "$rev" >"$dir/.fake-head" || exit 1
  ;;
rev-parse)
  case "$1" in
  --git-dir)
    if [ -n "$dir" ] && [ -e "$dir/.git" ]; then
      printf '%s\n' "$dir/.git"
    else
      exit 1
    fi
    ;;
  HEAD)
    cat "$dir/.fake-head" 2>/dev/null || exit 1
    ;;
  *)
    exit 1
    ;;
  esac
  ;;
status)
  if [ -f "$dir/.fake-status" ]; then cat "$dir/.fake-status"; fi
  ;;
*)
  echo "fake git: unexpected $cmd $*" >&2
  exit 1
  ;;
esac
""",
    )


def install_fake_rustc(bin_dir: Path) -> None:
    text = RUST_TOOLCHAIN.read_text(encoding="utf-8")
    match = re.search(r'^\s*channel\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if match is None:
        raise AssertionError("rust-toolchain.toml missing channel")
    write_executable(
        bin_dir / "rustc",
        f"#!/bin/sh\necho 'rustc {match.group(1)} (0000000 2026-01-01)'\n",
    )


def install_fake_cargo(bin_dir: Path) -> None:
    write_executable(
        bin_dir / "cargo",
        """#!/bin/sh
printf '%s\n' "$*" >>"${FAKE_CARGO_LOG:?}"
""",
    )


def prepare(tmp: Path) -> tuple[Path, Path, Path, Path]:
    root = tmp / "repo"
    (root / "scripts").mkdir(parents=True)
    for script in (CHECK, FETCH, DEV, TOOLCHAIN):
        shutil.copy2(script, root / "scripts" / script.name)
    shutil.copy2(PIN_FILE, root / PIN_FILE.name)
    shutil.copy2(RUST_TOOLCHAIN, root / RUST_TOOLCHAIN.name)
    bin_dir = tmp / "bin"
    bin_dir.mkdir()
    install_fake_git(bin_dir)
    install_fake_rustc(bin_dir)
    install_fake_cargo(bin_dir)
    git_log = tmp / "git.log"
    cargo_log = tmp / "cargo.log"
    return root, bin_dir, git_log, cargo_log


def make_vendor(root: Path, head: str = PIN, status: str = "") -> Path:
    vendor = root / "vendor" / "rune"
    (vendor / ".git").mkdir(parents=True)
    (vendor / ".fake-head").write_text(head + "\n", encoding="utf-8")
    if status:
        (vendor / ".fake-status").write_text(status, encoding="utf-8")
    return vendor


def rewrite_pin(root: Path, revision: str) -> None:
    pin_file = root / PIN_FILE.name
    text = pin_file.read_text(encoding="utf-8")
    pin_file.write_text(text.replace(PIN, revision), encoding="utf-8")


def run_script(
    root: Path,
    bin_dir: Path,
    git_log: Path,
    script: str,
    args: list[str] | None = None,
    cargo_log: Path | None = None,
    **env_extra: str,
) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env["PATH"] = str(bin_dir) + os.pathsep + env.get("PATH", "")
    env["FAKE_GIT_LOG"] = str(git_log)
    if cargo_log is not None:
        env["FAKE_CARGO_LOG"] = str(cargo_log)
    for name in ("CV_RUNE_REV", "CV_RUNE_FETCH_FORCE", "CV_ALLOW_TOOLCHAIN_DRIFT"):
        env.pop(name, None)
    env.update(env_extra)
    return subprocess.run(
        ["bash", f"scripts/{script}"] + (args or []),
        cwd=root,
        env=env,
        capture_output=True,
        text=True,
    )


def git_commands(log: Path) -> list[str]:
    if not log.exists():
        return []
    return log.read_text(encoding="utf-8").splitlines()


class RunePinFileTests(unittest.TestCase):
    def test_canonical_pin_is_one_full_lowercase_commit_id(self) -> None:
        self.assertRegex(PIN, r"^[0-9a-f]{40}$")

    def test_canonical_pin_names_the_rune_repository(self) -> None:
        text = PIN_FILE.read_text(encoding="utf-8")
        self.assertIn('repository = "https://github.com/anomalyco/rune"', text)


@unittest.skipIf(os.name == "nt", "the fake git, cargo, and rustc are POSIX shell executables")
class CheckRunePinTests(unittest.TestCase):
    def test_wrong_vendor_revision_is_a_direct_pin_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            make_vendor(root, head=ZERO_REV)

            result = run_script(root, bin_dir, git_log, "check-rune-pin.sh")

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("error: rune pin mismatch", result.stderr)
            self.assertIn(f"expected: {PIN}", result.stderr)
            self.assertIn(f"actual:   {ZERO_REV}", result.stderr)
            self.assertIn("./scripts/fetch-rune.sh", result.stderr)

    def test_matching_vendor_revision_passes_silently(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            make_vendor(root)

            result = run_script(root, bin_dir, git_log, "check-rune-pin.sh")

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stderr, "")

    def test_missing_vendor_names_the_fetch_remediation(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)

            result = run_script(root, bin_dir, git_log, "check-rune-pin.sh")

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("vendor/rune is not a git checkout", result.stderr)
            self.assertIn("./scripts/fetch-rune.sh", result.stderr)

    def test_check_reads_the_revision_from_the_pin_file(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            rewrite_pin(root, ONE_REV)
            make_vendor(root, head=ONE_REV)

            result = run_script(root, bin_dir, git_log, "check-rune-pin.sh")

            self.assertEqual(result.returncode, 0, result.stderr)

    @unittest.skipIf(shutil.which("git") is None, "git is required")
    def test_plain_vendor_directory_is_not_mistaken_for_the_outer_checkout(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root = tmp / "repo"
            (root / "scripts").mkdir(parents=True)
            shutil.copy2(CHECK, root / "scripts" / CHECK.name)
            shutil.copy2(PIN_FILE, root / PIN_FILE.name)
            subprocess.run(["git", "init"], cwd=root, check=True, capture_output=True)
            (root / "vendor" / "rune").mkdir(parents=True)
            env = os.environ.copy()
            env.pop("CV_RUNE_REV", None)

            result = subprocess.run(
                ["bash", "scripts/check-rune-pin.sh"],
                cwd=root,
                env=env,
                capture_output=True,
                text=True,
            )

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("vendor/rune is not a git checkout", result.stderr)
            self.assertIn("./scripts/fetch-rune.sh", result.stderr)

    def test_dev_stops_at_a_pin_mismatch_before_cargo_runs(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, cargo_log = prepare(tmp)
            make_vendor(root, head=ZERO_REV)

            result = run_script(root, bin_dir, git_log, "dev.sh", cargo_log=cargo_log)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("error: rune pin mismatch", result.stderr)
            self.assertFalse(cargo_log.exists())

    def test_dev_fetches_a_missing_vendor_then_runs_cargo(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, cargo_log = prepare(tmp)

            result = run_script(root, bin_dir, git_log, "dev.sh", cargo_log=cargo_log)

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("run -p cv-app --", cargo_log.read_text(encoding="utf-8"))
            self.assertIn("clone", "\n".join(git_commands(git_log)))


@unittest.skipIf(os.name == "nt", "the fake git is a POSIX shell executable")
class FetchRuneTests(unittest.TestCase):
    def test_dirty_vendor_is_refused_before_fetch_or_checkout(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            make_vendor(root, status=" M crates/rune/src/lib.rs\n")

            result = run_script(root, bin_dir, git_log, "fetch-rune.sh")

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("uncommitted changes", result.stderr)
            self.assertIn("--force", result.stderr)
            commands = git_commands(git_log)
            self.assertFalse(any(line.startswith("fetch ") for line in commands), commands)
            self.assertFalse(any(line.startswith("checkout ") for line in commands), commands)

    def test_force_flag_checkouts_over_a_dirty_vendor(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            vendor = make_vendor(root, head=ZERO_REV, status=" M crates/rune/src/lib.rs\n")

            result = run_script(root, bin_dir, git_log, "fetch-rune.sh", ["--force"])

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("checkout -q --force " + PIN, git_commands(git_log))
            self.assertEqual((vendor / ".fake-head").read_text(encoding="utf-8").strip(), PIN)

    def test_force_env_checkouts_over_a_dirty_vendor(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            make_vendor(root, status="?? scratch.txt\n")

            result = run_script(
                root,
                bin_dir,
                git_log,
                "fetch-rune.sh",
                CV_RUNE_FETCH_FORCE="1",
            )

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("checkout -q --force " + PIN, git_commands(git_log))

    def test_clean_wrong_revision_converges_to_the_pin(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            vendor = make_vendor(root, head=ZERO_REV)

            result = run_script(root, bin_dir, git_log, "fetch-rune.sh")

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((vendor / ".fake-head").read_text(encoding="utf-8").strip(), PIN)
            self.assertIn(f"rune @ {PIN}", result.stdout)

    def test_fetch_reads_the_revision_from_the_pin_file(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            rewrite_pin(root, ONE_REV)
            vendor = make_vendor(root, head=ZERO_REV)

            result = run_script(root, bin_dir, git_log, "fetch-rune.sh")

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((vendor / ".fake-head").read_text(encoding="utf-8").strip(), ONE_REV)
            self.assertIn("checkout -q " + ONE_REV, git_commands(git_log))

    def test_unknown_argument_is_refused_before_touching_the_vendor(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            root, bin_dir, git_log, _cargo_log = prepare(tmp)
            make_vendor(root, head=ZERO_REV)

            result = run_script(root, bin_dir, git_log, "fetch-rune.sh", ["--wat"])

            self.assertNotEqual(result.returncode, 0)
            self.assertIn("usage:", result.stderr)
            self.assertEqual(git_commands(git_log), [])

    @unittest.skipIf(shutil.which("git") is None, "git is required")
    def test_real_git_dirty_vendor_requires_force_and_force_preserves_untracked_files(self) -> None:
        with tempfile.TemporaryDirectory() as raw_tmp:
            tmp = Path(raw_tmp)
            source = tmp / "rune-source"
            source.mkdir()

            def git(*args: str) -> str:
                result = subprocess.run(
                    ["git", "-C", str(source)] + list(args),
                    check=True,
                    capture_output=True,
                    text=True,
                )
                return result.stdout.strip()

            git("init")
            git("config", "uploadpack.allowAnySHA1InWant", "true")
            tracked = source / "tracked.txt"
            tracked.write_text("old\n", encoding="utf-8")
            git("add", "tracked.txt")
            git("-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-m", "old")
            pinned = git("rev-parse", "HEAD")
            tracked.write_text("newer than the pin\n", encoding="utf-8")
            git("add", "tracked.txt")
            git("-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-m", "newer")

            root = tmp / "repo"
            (root / "scripts").mkdir(parents=True)
            shutil.copy2(CHECK, root / "scripts" / CHECK.name)
            shutil.copy2(FETCH, root / "scripts" / FETCH.name)
            pin_text = PIN_FILE.read_text(encoding="utf-8")
            pin_text = pin_text.replace("https://github.com/anomalyco/rune", str(source))
            pin_text = pin_text.replace(PIN, pinned)
            (root / PIN_FILE.name).write_text(pin_text, encoding="utf-8")

            def run_fetch(*args: str) -> subprocess.CompletedProcess[str]:
                env = os.environ.copy()
                for name in ("CV_RUNE_REV", "CV_RUNE_FETCH_FORCE"):
                    env.pop(name, None)
                return subprocess.run(
                    ["bash", "scripts/fetch-rune.sh"] + list(args),
                    cwd=root,
                    env=env,
                    capture_output=True,
                    text=True,
                )

            result = run_fetch()
            self.assertEqual(result.returncode, 0, result.stderr)
            vendor = root / "vendor" / "rune"
            vendor_tracked = vendor / "tracked.txt"
            self.assertEqual(vendor_tracked.read_text(encoding="utf-8"), "old\n")

            vendor_tracked.write_text("local edit\n", encoding="utf-8")
            result = run_fetch()
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("dirty vendor/rune checkout", result.stderr)
            self.assertEqual(vendor_tracked.read_text(encoding="utf-8"), "local edit\n")

            (vendor / "scratch.txt").write_text("keep me\n", encoding="utf-8")
            result = run_fetch("--force")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(vendor_tracked.read_text(encoding="utf-8"), "old\n")
            self.assertEqual((vendor / "scratch.txt").read_text(encoding="utf-8"), "keep me\n")


class BuildEntrypointIntegrationTests(unittest.TestCase):
    def test_local_build_and_qa_entrypoints_invoke_the_pin_check(self) -> None:
        callers = [
            "scripts/dev.sh",
            "scripts/lint.sh",
            "scripts/check-ui-png.sh",
            "scripts/ui-explore.sh",
        ]
        for caller in callers:
            with self.subTest(caller=caller):
                text = (ROOT / caller).read_text(encoding="utf-8")
                self.assertIn("check-rune-pin.sh", text)

    def test_ci_fetches_then_invokes_the_same_pin_check(self) -> None:
        workflows = [
            ".github/workflows/ci.yml",
            ".github/workflows/live-smoke.yml",
        ]
        for workflow in workflows:
            with self.subTest(workflow=workflow):
                text = (ROOT / workflow).read_text(encoding="utf-8")
                self.assertRegex(
                    text,
                    r"\./scripts/fetch-rune\.sh\n\s+\./scripts/check-rune-pin\.sh",
                )


if __name__ == "__main__":
    unittest.main()
