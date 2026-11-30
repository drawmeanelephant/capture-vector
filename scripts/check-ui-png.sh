#!/usr/bin/env bash
# PNG goldens for the shell's named scenes plus the scripted F6 focus
# state, on the canonical rasterizer only (Linux + Lavapipe). Elsewhere
# this exits 0: the cross-OS gate is the element-tree/layout JSON
# (`cargo test -p cv-app --test goldens`).
#
#   scripts/check-ui-png.sh            # compare against fixtures/ui/golden/png
#   CV_BLESS=1 scripts/check-ui-png.sh # rewrite the goldens (review the diff!)
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$(uname -s)" != "Linux" ]; then
  echo "check-ui-png: not the canonical rasterizer ($(uname -s)); skipping"
  exit 0
fi
export WGPU_BACKEND="${WGPU_BACKEND:-vulkan}"

SCENES=(canary palette light store-corrupt pages outputs activity broken-parent activity-broken empty pages-watch-dead audit-empty audit audit-detail audit-degraded publish publish-detail publish-empty publish-degraded editor editor-cjk editor-close)
GOLD=fixtures/ui/golden/png
OUT=target/ui
mkdir -p "$GOLD" "$OUT"
cargo build -q -p cv-app -p xtask 2>/dev/null || cargo build -p cv-app -p xtask

fail=0
for s in "${SCENES[@]}"; do
  if ! ./target/debug/cv-app --scene "$s" --snap "$OUT/$s.png" >"$OUT/$s.log" 2>&1; then
    echo "check-ui-png: cv-app --scene $s --snap failed:"
    cat "$OUT/$s.log"
    exit 2
  fi
  if [ "${CV_BLESS:-}" = "1" ]; then
    cp "$OUT/$s.png" "$GOLD/$s.png"
    echo "blessed $GOLD/$s.png"
  elif ! ./target/debug/xtask png-diff "$GOLD/$s.png" "$OUT/$s.png" --tolerance 8 --max-ratio 0.002; then
    echo "  actual: $OUT/$s.png"
    fail=1
  fi
done

FOCUS_SCRIPT="$OUT/pages-f6-focus.script.json"
cat >"$FOCUS_SCRIPT" <<'JSON'
[
  {"t": 0.3, "type": "key", "name": "F6"},
  {"t": 0.8, "type": "mark", "name": "f6-focus"}
]
JSON
if ! ./target/debug/cv-app --scene pages --script "$FOCUS_SCRIPT" --at mark:f6-focus \
  --snap "$OUT/pages-f6-focus.png" --tree "$OUT/pages-f6-focus.tree.json" \
  >"$OUT/pages-f6-focus.log" 2>&1; then
  echo "check-ui-png: cv-app pages F6 focus capture failed:"
  cat "$OUT/pages-f6-focus.log"
  exit 2
fi
python3 - "$OUT/pages-f6-focus.tree.json" <<'PY'
import json
import sys

path = sys.argv[1]
with open(path, encoding="utf-8") as handle:
    tree = json.load(handle)
focused = [e for e in tree.get("elements", []) if e.get("focused") is True]
if len(focused) != 1:
    print(f"check-ui-png: expected one focused element in {path}, found {len(focused)}")
    sys.exit(2)
if focused[0].get("key") != "field-relations-expand":
    print(f"check-ui-png: F6 focused {focused[0].get('key')!r}, not the relations disclosure")
    sys.exit(2)
if focused[0].get("focusVisible") is not True:
    print("check-ui-png: focused relations disclosure does not report focusVisible")
    sys.exit(2)
PY
if [ "${CV_BLESS:-}" = "1" ]; then
  cp "$OUT/pages-f6-focus.png" "$GOLD/pages-f6-focus.png"
  echo "blessed $GOLD/pages-f6-focus.png"
elif ! ./target/debug/xtask png-diff "$GOLD/pages-f6-focus.png" "$OUT/pages-f6-focus.png" --tolerance 8 --max-ratio 0.002; then
  echo "  actual: $OUT/pages-f6-focus.png"
  fail=1
fi

# Signature effects (issue #57) need the `effects` build. Lavapipe renders
# them deterministically; the effects scene snaps 0.3 s in, while the
# build glow is up. The canary is re-checked under that build too: with
# no effect slots the compositor draws Rune's default frame.
cargo build -q -p cv-app --features effects 2>/dev/null || cargo build -p cv-app --features effects
for s in effects canary; do
  at=()
  [ "$s" = effects ] && at=(--at 0.3)
  if ! ./target/debug/cv-app --scene "$s" "${at[@]}" --snap "$OUT/$s.fx.png" >"$OUT/$s.fx.log" 2>&1; then
    echo "check-ui-png: effects build --scene $s --snap failed:"
    cat "$OUT/$s.fx.log"
    exit 2
  fi
  if [ "${CV_BLESS:-}" = "1" ] && [ "$s" = effects ]; then
    cp "$OUT/$s.fx.png" "$GOLD/$s.png"
    echo "blessed $GOLD/$s.png"
  elif ! ./target/debug/xtask png-diff "$GOLD/$s.png" "$OUT/$s.fx.png" --tolerance 8 --max-ratio 0.002; then
    echo "  actual: $OUT/$s.fx.png"
    fail=1
  fi
done
exit "$fail"
