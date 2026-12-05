#!/usr/bin/env bash
# capture-content-audit-fixtures.sh — capture REAL boris-content-audit
# reports into fixtures/captures/content-audit/. Hand-authored audit report
# JSON is banned: every report there comes from the pinned binary run over
# the checked-in fixtures/corpus-src/content-audit-* inputs.
#
#   scripts/capture-content-audit-fixtures.sh
#
# Tool: CV_CONTENT_AUDIT_BIN, else vendor/boris-content-audit
#       (scripts/fetch-content-audit.sh builds it at the pin).
#
# Rewrites the [content_audit_captures] table in fixtures/MANIFEST.toml and
# preserves every other named table wherever it appeared. Successful runs use
# --quiet; argv and error stderr are normalized by replacing the fresh scratch
# root with capture_root. A rerun at the same pins is byte-identical.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
source "$ROOT/scripts/fixture-sha256.sh"
FIX="$ROOT/fixtures"
MANIFEST="$FIX/MANIFEST.toml"

AUDIT="${CV_CONTENT_AUDIT_BIN:-$ROOT/vendor/boris-content-audit/zig-out/bin/boris-content-audit}"
[ -x "$AUDIT" ] || { echo "capture-content-audit-fixtures: no audit tool at $AUDIT (run scripts/fetch-content-audit.sh or set CV_CONTENT_AUDIT_BIN)" >&2; exit 1; }

pin() { sed -n '/^\[content_audit\]$/,/^\[/p' "$MANIFEST" | sed -n "s/^$1 = \"\(.*\)\"$/\1/p" | head -1; }
pin_commit=$(pin commit)
pin_tool_id=$(pin tool_id)
[ -n "$pin_commit" ] && [ -n "$pin_tool_id" ] || { echo "capture-content-audit-fixtures: MANIFEST.toml has no [content_audit] pin" >&2; exit 1; }

# --build-info proves the binary's provenance when the full commit is supplied
# at build time; the checkout proves which exact source tree produced it.
checkout="$(cd "$(dirname "$AUDIT")/../.." && pwd)"
if head=$(git -C "$checkout" rev-parse HEAD 2>/dev/null); then
  [ "$head" = "$pin_commit" ] || { echo "capture-content-audit-fixtures: $checkout is at $head, pin is $pin_commit" >&2; exit 1; }
else
  echo "capture-content-audit-fixtures: $checkout is not a git checkout; cannot confirm commit $pin_commit" >&2
  echo "capture-content-audit-fixtures: capture through scripts/fetch-content-audit.sh or a binary inside the pinned checkout" >&2
  exit 1
fi
tool_id=$("$AUDIT" --version | head -1)
[ "$tool_id" = "$pin_tool_id" ] || { echo "capture-content-audit-fixtures: audit tool is $tool_id, pin is $pin_tool_id" >&2; exit 1; }
build_info=$("$AUDIT" --build-info | head -1)
expected_build_info="{\"format\": \"boris-content-audit-build-info\", \"schemaVersion\": \"1\", \"version\": \"$pin_tool_id\", \"vcsRevision\": \"$pin_commit\"}"
[ "$build_info" = "$expected_build_info" ] || { echo "capture-content-audit-fixtures: build-info does not prove $pin_tool_id at $pin_commit" >&2; exit 1; }

DEST="$FIX/captures/content-audit"
rm -rf "$DEST"
mkdir -p "$DEST" "$ROOT/target"
scratch=$(mktemp -d "$ROOT/target/content-audit-capture.XXXXXX")
scratch=$(cd "$scratch" && pwd -P)
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/cases" "$scratch/out" "$scratch/policy-controls"
cp "$FIX/corpus-src/content-audit-policy-controls/malformed-policy.json" "$scratch/policy-controls/malformed-policy.json"

stage_case() {
  src=$1
  dst=$2
  mkdir -p "$scratch/cases/$dst"
  cp -R "$FIX/corpus-src/content-audit-$src/." "$scratch/cases/$dst/"
}

# run_capture <capture-dir> <case-root> <policy> <expected-exit> <out> [extra args]
# policy is `default` for <case-root>/policy.json, `none` to omit --policy, or
# an exact policy path. argv.txt records the arguments exactly as passed, one
# per line and without the executable name (the lab capture convention).
run_capture() {
  capture_rel=$1
  case_root=$2
  policy=$3
  expected=$4
  out=$5
  shift 5

  cap="$DEST/$capture_rel"
  mkdir -p "$cap"
  args=(
    "--mode=poetry"
    "--root=$case_root"
    "--content-root=content"
  )
  case "$policy" in
    default) args+=("--policy=$case_root/policy.json") ;;
    none) ;;
    *) args+=("--policy=$policy") ;;
  esac
  args+=(
    "--out=$out"
    "--format=json"
    "--quiet"
  )
  args+=("$@")

  printf '%s\n' "${args[@]}" > "$cap/argv.txt"
  set +e
  "$AUDIT" "${args[@]}" > "$cap/stdout.txt" 2> "$cap/stderr.txt"
  code=$?
  set -e
  printf '%s\n' "$code" > "$cap/exit-code.txt"
  if [ "$code" -ne "$expected" ]; then
    echo "capture-content-audit-fixtures: $capture_rel exited $code, expected $expected" >&2
    cat "$cap/stderr.txt" >&2
    exit 1
  fi
  if [ -d "$out" ]; then
    mkdir -p "$cap/out"
    cp -R "$out/." "$cap/out/"
  fi
}


# run_generic_capture <capture-dir> <case-root> <rules-file> <expected-exit> <out> [extra args]
# Generic mode has no poetry policy/format inputs. Its byte-stable artifacts are
# findings.v1.json and, when --previous-findings is passed, baseline.v1.json.
run_generic_capture() {
  capture_rel=$1
  case_root=$2
  rules_file=$3
  expected=$4
  out=$5
  shift 5

  cap="$DEST/$capture_rel"
  mkdir -p "$cap"
  args=(
    "--mode=generic"
    "--root=$case_root"
    "--content-root=content"
    "--rules=$rules_file"
    "--out=$out"
    "--quiet"
  )
  args+=("$@")

  printf '%s\n' "${args[@]}" > "$cap/argv.txt"
  set +e
  "$AUDIT" "${args[@]}" > "$cap/stdout.txt" 2> "$cap/stderr.txt"
  code=$?
  set -e
  printf '%s\n' "$code" > "$cap/exit-code.txt"
  if [ "$code" -ne "$expected" ]; then
    echo "capture-content-audit-fixtures: $capture_rel exited $code, expected $expected" >&2
    cat "$cap/stderr.txt" >&2
    exit 1
  fi
  if [ -d "$out" ]; then
    mkdir -p "$cap/out"
    cp -R "$out/." "$cap/out/"
  fi
}

stage_case clean clean
stage_case policy-findings policy-findings
stage_case malformed-record malformed-record
stage_case mapping-disagreement mapping-disagreement
stage_case duplicate-id duplicate-id
stage_case filtered-collections filtered-collections
stage_case clean delta
stage_case e2e e2e
stage_case generic generic
stage_case populations populations
stage_case mechanisms mechanisms
stage_case baseline baseline

run_capture clean "$scratch/cases/clean" default 0 "$scratch/out/clean"
run_capture policy-findings "$scratch/cases/policy-findings" default 0 "$scratch/out/policy-findings"
run_capture malformed-record "$scratch/cases/malformed-record" default 1 "$scratch/out/malformed-record"
run_capture mapping-disagreement "$scratch/cases/mapping-disagreement" default 1 "$scratch/out/mapping-disagreement"
run_capture duplicate-id "$scratch/cases/duplicate-id" default 1 "$scratch/out/duplicate-id"
run_capture filtered-collections "$scratch/cases/filtered-collections" default 0 "$scratch/out/filtered-collections" "--collection=alpha"
run_capture zero-no-policy "$scratch/cases/clean" none 0 "$scratch/out/zero-no-policy"

# The end-to-end workspace is a Capture Vector workspace as well as audit
# input: publication profile, theme, named content root, substantive and
# placeholder coverage, missing coverage, explicit parent/policy/relation
# mapping evidence, malformed records (including a path-like id Boris rejects),
# a Textile page outside the Markdown audit family, and a structural mapping
# disagreement. Its delta mutation removes the substantive poem after the
# baseline and scoped runs.
run_capture e2e/baseline "$scratch/cases/e2e" default 1 "$scratch/out/e2e"
run_capture e2e/scoped "$scratch/cases/e2e" default 1 "$scratch/out/e2e-scoped" "--collection=lorelog"
rm "$scratch/cases/e2e/content/haikus/hai-substantive.md"
run_capture e2e/delta "$scratch/cases/e2e" default 1 "$scratch/out/e2e" "--previous-report=$scratch/out/e2e/report.json"

# The delta pair uses the same output directory twice. The baseline copy is
# committed before the mutated rerun atomically replaces it, so both halves of
# the pair remain visible while result/argv.txt proves the same-out form.
run_capture delta/baseline "$scratch/cases/delta" default 0 "$scratch/out/delta"
rm "$scratch/cases/delta/content/haikus/hai-100.md"
run_capture delta/result "$scratch/cases/delta" default 0 "$scratch/out/delta" "--previous-report=$scratch/out/delta/report.json"

# Contract-input failures stop before output creation, so these captures are
# transcripts only. Their stderr carries the scratch policy path before
# normalization.
run_capture missing-policy "$scratch/cases/clean" "$scratch/cases/clean/no-such-policy.json" 4 "$scratch/out/missing-policy"
run_capture malformed-policy "$scratch/cases/clean" "$scratch/policy-controls/malformed-policy.json" 4 "$scratch/out/malformed-policy"

# Generic source-audit captures use the upstream contract corpora copied into
# corpus-src. The baseline comparison consumes the real generic capture from
# this same script run, never a hand-written previous-findings document.
run_generic_capture generic "$scratch/cases/generic" "$scratch/cases/generic/filed-sample.rules.json" 0 "$scratch/out/generic"
run_generic_capture generic-reviewed "$scratch/cases/generic" "$scratch/cases/generic/filed-sample-reviewed.rules.json" 0 "$scratch/out/generic-reviewed"
run_generic_capture populations "$scratch/cases/populations" "$scratch/cases/populations/filed-populations.rules.json" 0 "$scratch/out/populations"
run_generic_capture mechanisms "$scratch/cases/mechanisms" "$scratch/cases/mechanisms/mechanisms.rules.json" 0 "$scratch/out/mechanisms"
run_generic_capture baseline "$scratch/cases/baseline" "$scratch/cases/baseline/current.rules.json" 0 "$scratch/out/baseline" "--previous-findings=$scratch/out/generic/findings.v1.json"
run_generic_capture baseline-continued "$scratch/cases/baseline" "$scratch/cases/baseline/continued.rules.json" 0 "$scratch/out/baseline-continued" "--previous-findings=$scratch/out/generic/findings.v1.json"
run_generic_capture baseline-costed "$scratch/cases/baseline" "$scratch/cases/baseline/current.rules.json" 0 "$scratch/out/baseline-costed" "--previous-findings=$scratch/out/generic/findings.v1.json" "--run-cost"

# Reports themselves carry no host paths, but argv and contract-error stderr
# do. Replace the canonical scratch root in every captured text byte. The
# output tree contains only UTF-8 JSON/text/marker files in this matrix.
python3 - "$scratch" "$DEST" <<'PY'
import sys
from pathlib import Path

root, dest = sys.argv[1:3]
root_bytes = root.encode("utf-8")
if not root_bytes or root_bytes == b"/CAPTURE_ROOT":
    raise SystemExit("capture-content-audit-fixtures: invalid scratch root")
for path in sorted(Path(dest).rglob("*")):
    if not path.is_file():
        continue
    data = path.read_bytes()
    path.write_bytes(data.replace(root_bytes, b"/CAPTURE_ROOT"))
PY

# Remove only the table this script owns. Tool pins and other capture tables
# survive even when they were written below [content_audit_captures].
above=$(python3 "$ROOT/scripts/manifest-tables.py" remove "$MANIFEST" content_audit_captures)
tmp="$MANIFEST.tmp"
{
  printf '%s\n\n' "$above"
  echo '[content_audit_captures]'
  echo '# Written by scripts/capture-content-audit-fixtures.sh; do not edit by hand.'
  echo '# The files table pins both the generated captures and the'
  echo '# corpus-src/content-audit-* inputs that produced them. Each run gets a'
  echo '# fresh canonical scratch root; occurrences of that root in captured text'
  echo '# are replaced with capture_root. run-cost.v1.json is upstream'
  echo '# noncanonical diagnostic evidence, so timing values are not byte-stable.'
  echo "tool_id = \"$tool_id\""
  echo "commit = \"$pin_commit\""
  echo 'capture_root = "/CAPTURE_ROOT"'
  echo 'capture_command = "scripts/capture-content-audit-fixtures.sh"'
  echo ''
  echo '[content_audit_captures.files]'
  ( cd "$FIX" && {
      find captures/content-audit -type f
      find corpus-src -path 'corpus-src/content-audit-*' -type f
    } | LC_ALL=C sort ) | while IFS= read -r f; do
    case "$f" in *'"'*|*\\*) echo "capture-content-audit-fixtures: unquotable path $f" >&2; exit 1 ;; esac
    h=$(fixture_sha256 "$FIX/$f") || exit 1
    echo "\"$f\" = \"$h\""
  done
} > "$tmp"
mv "$tmp" "$MANIFEST"
echo "done -> $DEST ($(find "$DEST" -type f | wc -l | tr -d ' ') files)"
