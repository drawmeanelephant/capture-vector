#!/usr/bin/env bash
# fetch-rune.sh — vendor rune at the pinned dev rev into vendor/rune.
# Why this exists (spike/FINDINGS.md): rune CANNOT be a git dependency —
# it patches parley_engine/winit/wgpu-hal/sctk-adwaita/accesskit_* via
# local vendor paths, and a dependency's [patch] never propagates.
# Consumers must vendor rune and replicate the six-entry [patch.crates-io]
# block in their workspace root Cargo.toml (see the block at the bottom).
#
# The canonical pin lives in rune-pin.toml. CV_RUNE_REV is an explicit local
# override for bisecting rune. A dirty vendor checkout is never checked out
# over unless --force (or CV_RUNE_FETCH_FORCE=1) is explicit; force uses
# git checkout --force semantics, so untracked files that do not block the
# checkout remain in place.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PIN_FILE="$ROOT/rune-pin.toml"
DEST="$ROOT/vendor/rune"

usage() {
  echo "usage: $0 [--force]"
}

force=0
for arg in "$@"; do
  case "$arg" in
    --force) force=1 ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done
if [ "${CV_RUNE_FETCH_FORCE:-0}" = "1" ]; then
  force=1
fi

pin_field() {
  sed -n "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*\"\([^\"]*\)\".*/\1/p" "$PIN_FILE" | head -n 1
}

if [ ! -f "$PIN_FILE" ]; then
  echo "error: fetch-rune: missing $PIN_FILE" >&2
  exit 1
fi
REPO="$(pin_field repository)"
PIN_REV="$(pin_field revision)"
REV="${CV_RUNE_REV:-$PIN_REV}"
if [ -z "$REPO" ] || [ -z "$PIN_REV" ]; then
  echo "error: fetch-rune: $PIN_FILE must set repository and revision" >&2
  exit 1
fi
if ! printf '%s\n' "$REV" | grep -Eq '^[0-9a-f]{40}$'; then
  echo "error: fetch-rune: revision '$REV' is not a 40-character lowercase git commit id" >&2
  exit 1
fi

# .git is a file, not a dir, when the vendor is a linked worktree.
# Test it directly: git rev-parse would otherwise walk up and mistake the
# enclosing capture-vector checkout for the vendor checkout.
cloned=0
if [ ! -e "$DEST/.git" ]; then
  git clone --no-checkout "$REPO" "$DEST"
  cloned=1
fi

# A fresh --no-checkout clone reports every tracked file as deleted until the
# pinned checkout below materializes it; that is not pre-existing vendor work.
dirty=""
if [ "$cloned" -eq 0 ]; then
  dirty="$(git -C "$DEST" status --porcelain)"
fi
if [ -n "$dirty" ] && [ "$force" -ne 1 ]; then
  cat >&2 <<EOF
error: fetch-rune: dirty vendor/rune checkout has uncommitted changes; refusing to check out over them
$dirty
  inspect: git -C vendor/rune status --short
  remediation: preserve or discard the changes, then rerun ./scripts/fetch-rune.sh
  explicit overwrite: ./scripts/fetch-rune.sh --force (or CV_RUNE_FETCH_FORCE=1 ./scripts/fetch-rune.sh)
EOF
  exit 1
fi
if [ -n "$dirty" ]; then
  echo "fetch-rune: --force: checking out over tracked changes in vendor/rune" >&2
fi

git -C "$DEST" fetch --depth 1 origin "$REV" || git -C "$DEST" fetch origin "$REV"
if [ "$force" -eq 1 ]; then
  git -C "$DEST" checkout -q --force "$REV"
else
  git -C "$DEST" checkout -q "$REV"
fi
"$ROOT/scripts/check-rune-pin.sh"
echo "rune @ $(git -C "$DEST" rev-parse HEAD) -> $DEST"
echo "consumer Cargo.toml needs:"
cat <<'TOML'
[patch.crates-io]
wgpu-hal = { path = "vendor/rune/vendor/wgpu-hal" }
winit = { path = "vendor/rune/vendor/winit" }
sctk-adwaita = { path = "vendor/rune/vendor/sctk-adwaita" }
parley_engine = { path = "vendor/rune/vendor/parley_engine" }
accesskit_windows = { path = "vendor/rune/vendor/accesskit_windows" }
accesskit_macos = { path = "vendor/rune/vendor/accesskit_macos" }
TOML
