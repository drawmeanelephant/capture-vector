#!/usr/bin/env bash
# fetch-content-audit.sh — build boris-content-audit at the pinned commit
# into vendor/boris-content-audit (gitignored).
#
# The pin lives in fixtures/MANIFEST.toml [content_audit]; the
# cv_engine::content_audit::PINNED mirror is checked against it by
# `cargo test -p cv-engine --test pin`. Needs git, python3, a Zig compiler
# release in the pinned major.minor series, and network for the clone. The
# exact zig_version in the manifest is the Zig compiler version recorded in
# the tool pin; zig_series is the supported compiler series. A schema-1 pin
# without zig_series derives the series from zig_version; when present, the
# two must agree. macOS and Linux are the supported acquisition platforms;
# Windows remains unproven and fails explicitly.
#
#   ./scripts/fetch-content-audit.sh
#   ZIG=/path/to/zig ./scripts/fetch-content-audit.sh   # POSIX shells
#   export CV_CONTENT_AUDIT_BIN="$PWD/vendor/boris-content-audit/zig-out/bin/boris-content-audit"
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MANIFEST="$ROOT/fixtures/MANIFEST.toml"
DEST="$ROOT/vendor/boris-content-audit"
ZIG="${ZIG:-zig}"

case "$(uname -s)" in
  Darwin|Linux) ;;
  *)
    echo "fetch-content-audit: unsupported platform $(uname -s); acquisition is proven only on macOS and Linux (Windows remains unproven)" >&2
    exit 1
    ;;
esac

pin() {
  sed -n '/^\[content_audit\]$/,/^\[/s/^'"$1"' = "\(.*\)"$/\1/p' "$MANIFEST"
}
pin_present() {
  sed -n '/^\[content_audit\]$/,/^\[/p' "$MANIFEST" | grep -q "^$1 = "
}
REPO=$(pin repo)
COMMIT=$(pin commit)
TOOL_ID=$(pin tool_id)
IMPLEMENTATION_VERSION=$(pin implementation_version)
BUILD_INFO_FORMAT=$(pin build_info_format)
BUILD_INFO_SCHEMA_VERSION=$(pin build_info_schema_version)
BORIS_GRAMMAR_PIN=$(pin boris_grammar_pin)
ZIG_SERIES=$(pin zig_series)
ZIG_VERSION=$(pin zig_version)
if [ -z "$REPO" ] || [ -z "$COMMIT" ] || [ -z "$TOOL_ID" ] || \
   [ -z "$IMPLEMENTATION_VERSION" ] || [ -z "$BUILD_INFO_FORMAT" ] || \
   [ -z "$BUILD_INFO_SCHEMA_VERSION" ] || [ -z "$BORIS_GRAMMAR_PIN" ] || \
   [ -z "$ZIG_VERSION" ]; then
  echo "fetch-content-audit: no complete [content_audit] pin in $MANIFEST" >&2
  exit 1
fi
if ! printf '%s\n' "$COMMIT" | grep -Eq '^[0-9a-f]{40}$'; then
  echo "fetch-content-audit: content-audit commit pin $COMMIT is not a 40-character lowercase git commit id" >&2
  exit 1
fi
if [ "$TOOL_ID" != "boris-content-audit/$IMPLEMENTATION_VERSION" ]; then
  echo "fetch-content-audit: content-audit tool_id pin $TOOL_ID does not match implementation_version $IMPLEMENTATION_VERSION" >&2
  exit 1
fi

series_re='^(0|[1-9][0-9]*)[.](0|[1-9][0-9]*)$'
release_re='^(0|[1-9][0-9]*)[.](0|[1-9][0-9]*)[.](0|[1-9][0-9]*)$'
if [[ ! $ZIG_VERSION =~ $release_re ]]; then
  echo "fetch-content-audit: content-audit zig_version pin $ZIG_VERSION is not a release semver" >&2
  exit 1
fi
zig_version_series="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}"
if ! pin_present zig_series; then
  ZIG_SERIES=$zig_version_series
fi
if [[ ! $ZIG_SERIES =~ $series_re ]]; then
  echo "fetch-content-audit: content-audit zig_series pin $ZIG_SERIES is not a major.minor series" >&2
  exit 1
fi
if [ "$zig_version_series" != "$ZIG_SERIES" ]; then
  echo "fetch-content-audit: content-audit zig_version pin $ZIG_VERSION is outside zig_series $ZIG_SERIES" >&2
  exit 1
fi

unsupported_zig() {
  echo "fetch-content-audit: zig $1 is unsupported; need a release version in the zig $ZIG_SERIES.x series (tool pin recorded zig $ZIG_VERSION)" >&2
  exit 1
}

# A relative executable path is relative to the caller's cwd, not to the
# tool checkout this script cd's into for the build. Resolve it before the
# first cd; a bare command name such as ZIG=zig still uses PATH.
case $ZIG in
  /*) ;;
  */*)
    if [ -e "$ZIG" ]; then
      zig_dir=${ZIG%/*}
      zig_base=${ZIG##*/}
      zig_dir_abs=$(CDPATH="" cd -- "$zig_dir" 2>/dev/null && pwd -P) || {
        echo "fetch-content-audit: could not resolve the ZIG executable directory" >&2
        exit 1
      }
      ZIG="$zig_dir_abs/$zig_base"
    fi
    ;;
esac

if ! found_zig=$("$ZIG" version 2>/dev/null); then
  echo "fetch-content-audit: selected zig is not executable; need zig $ZIG_SERIES.x on PATH or in ZIG" >&2
  exit 1
fi
if [[ ! $found_zig =~ $release_re ]]; then
  unsupported_zig "$found_zig"
fi
found_zig_series="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}"
if [ "$found_zig_series" != "$ZIG_SERIES" ]; then
  unsupported_zig "$found_zig"
fi

# .git is a file, not a dir, when the checkout is a linked worktree. Test it
# directly: git rev-parse would otherwise walk upward and mistake the enclosing
# capture-vector checkout for the pinned tool checkout.
cloned=0
if [ ! -e "$DEST/.git" ]; then
  if [ -e "$DEST" ] && [ ! -d "$DEST" ]; then
    echo "fetch-content-audit: $DEST exists but is not a git checkout directory; refusing to use it" >&2
    exit 1
  fi
  if [ -d "$DEST" ]; then
    if ! entries=$(ls -A "$DEST" 2>/dev/null); then
      echo "fetch-content-audit: cannot inspect $DEST; refusing to use it" >&2
      exit 1
    fi
    if [ -n "$entries" ]; then
      echo "fetch-content-audit: $DEST exists but is not a git checkout; refusing to use a nonempty plain directory" >&2
      exit 1
    fi
  fi
  git clone --no-checkout "$REPO" "$DEST"
  cloned=1
fi

# A fresh --no-checkout clone reports every tracked file as deleted until the
# pinned checkout below materializes it; that is not pre-existing vendor work.
# Otherwise any dirty state is outside the pin and must never be certified or
# checked out over by this acquisition path.
dirty=""
if [ "$cloned" -eq 0 ]; then
  if ! dirty=$(git -C "$DEST" status --porcelain); then
    echo "fetch-content-audit: cannot inspect git status in $DEST; refusing to build" >&2
    exit 1
  fi
fi
if [ -n "$dirty" ]; then
  cat >&2 <<EOF
fetch-content-audit: dirty vendor/boris-content-audit checkout has uncommitted changes; refusing to check out over them
$dirty
  inspect: git -C vendor/boris-content-audit status --short
  remediation: preserve or discard the changes, then rerun ./scripts/fetch-content-audit.sh
EOF
  exit 1
fi

git -C "$DEST" fetch --depth 1 origin "$COMMIT" || git -C "$DEST" fetch origin
git -C "$DEST" checkout -q --detach "$COMMIT"
actual_head=$(git -C "$DEST" rev-parse HEAD)
if [ "$actual_head" != "$COMMIT" ]; then
  echo "fetch-content-audit: checkout HEAD $actual_head does not match pinned commit $COMMIT; refusing to build" >&2
  exit 1
fi
( cd "$DEST" && "$ZIG" build --release=safe -Dvcs-revision="$COMMIT" )

BIN="$DEST/zig-out/bin/boris-content-audit"
found=$("$BIN" --version)
if [ "$found" != "$TOOL_ID" ]; then
  echo "fetch-content-audit: built $found, pinned $TOOL_ID" >&2
  exit 1
fi

build_info=$("$BIN" --build-info)
if ! python3 - "$build_info" "$TOOL_ID" "$COMMIT" "$BUILD_INFO_FORMAT" "$BUILD_INFO_SCHEMA_VERSION" <<'PY'
import json
import sys

raw, tool_id, commit, format_id, schema_version = sys.argv[1:6]
try:
    document = json.loads(raw)
except json.JSONDecodeError as error:
    print(f"fetch-content-audit: --build-info is not JSON: {error}", file=sys.stderr)
    raise SystemExit(1)
expected = {
    "format": format_id,
    "schemaVersion": schema_version,
    "version": tool_id,
    "vcsRevision": commit,
}
if "\n" in raw.strip() or document != expected or list(document) != list(expected):
    print(
        "fetch-content-audit: --build-info mismatch: "
        f"got {raw!r}, expected one line matching {expected!r}",
        file=sys.stderr,
    )
    raise SystemExit(1)
PY
then
  exit 1
fi

echo "boris-content-audit @ $(git -C "$DEST" rev-parse HEAD) -> $BIN"
echo "export CV_CONTENT_AUDIT_BIN=\"$BIN\""
