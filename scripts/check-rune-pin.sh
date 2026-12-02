#!/usr/bin/env bash
# check-rune-pin.sh — verify vendor/rune is checked out at the pinned rev.
#
# The canonical pin lives in rune-pin.toml. CV_RUNE_REV is an explicit local
# override for bisecting rune; keep it unset for normal development and CI.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PIN_FILE="$ROOT/rune-pin.toml"
DEST="$ROOT/vendor/rune"

pin_revision() {
  sed -n 's/^[[:space:]]*revision[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$PIN_FILE" | head -n 1
}

if [ ! -f "$PIN_FILE" ]; then
  echo "error: rune pin: missing $PIN_FILE" >&2
  exit 1
fi

pin="$(pin_revision)"
expected="$pin"
pin_source="rune-pin.toml"
if [ -n "${CV_RUNE_REV:-}" ]; then
  expected="$CV_RUNE_REV"
  pin_source="CV_RUNE_REV"
fi

if ! printf '%s\n' "$expected" | grep -Eq '^[0-9a-f]{40}$'; then
  echo "error: rune pin: expected revision '$expected' from $pin_source is not a 40-character lowercase git commit id" >&2
  exit 1
fi

if [ ! -e "$DEST/.git" ] || ! git -C "$DEST" rev-parse --git-dir >/dev/null 2>&1; then
  cat >&2 <<EOF
error: rune pin: vendor/rune is not a git checkout
  expected: $expected ($pin_source)
  remediation: ./scripts/fetch-rune.sh
EOF
  exit 1
fi

actual="$(git -C "$DEST" rev-parse HEAD)"
if [ "$actual" != "$expected" ]; then
  cat >&2 <<EOF
error: rune pin mismatch
  expected: $expected ($pin_source)
  actual:   $actual
  remediation: ./scripts/fetch-rune.sh
EOF
  exit 1
fi
