#!/usr/bin/env bash
# ui-explore.sh: collect UI evidence (screenshots, element trees, motion traces)
# for the exploratory UI issue. This is the canonical copy, versioned since
# issue #320; the original lived inside issue #90's body. Run from the
# capture-vector repo root after `cargo build -p cv-app`. Works in bash 3.2+
# (macOS), Linux, and Git Bash. Needs python3 for the audit row-key
# derivation (python3 is already a repo-scripts requirement).
#
#   bash scripts/ui-explore.sh            headless phases: env, scenes, interact, sizes
#   bash scripts/ui-explore.sh native     real-window replay (needs a desktop session)
#   bash scripts/ui-explore.sh rune       Rune's own effect demos (slow first build)
#   bash scripts/ui-explore.sh pack       scrub home paths and write the upload archives
#   CV_EXPLORE_EFFECTS=1 bash scripts/ui-explore.sh effects
#                                         opt-in signature-effects captures (slow feature build)
#
# Output: target/ui-explore/<os>/ and target/ui-explore-<os>-*.tgz
#         plus byte-identical upload-ready target/ui-explore-<os>-*.tar.gz copies
#
# UPLOAD REQUIRED: `.tgz` is not uploadable to a GitHub issue. `pack` writes
# `.tar.gz` copies next to it; attach the `.tar.gz` files, then verify every
# uploaded URL returns HTTP 200 before reporting the evidence run complete
# (the exact commands print again at the end of `pack`). Windows evidence was
# once lost by stopping at local archives; do not treat local archives as done.
#
# Audit row-key derivation (issue #320): the audit interaction targets one
# SEO-META-DESCRIPTION finding row whose element key ends in a content
# fingerprint. That fingerprint changes when fixture or diagnostic content
# changes, so the key is never hard-coded: the interact phase captures a
# fresh `audit` scene tree and derives the one element key with the semantic
# prefix `row-SEO-META-DESCRIPTION|page:index|`. Zero or multiple distinct
# matches are harness/data failures, not app regressions: the derivation
# step exits 65 (EX_DATAERR, a code cv-app does not use), the failure lands
# in runs.tsv and logs/interact.log like every other failure, and the audit
# marks are skipped. Set CV_AUDIT_ROW_KEY to a full row key to skip
# derivation when debugging. CV_EXPLORE_VIDEO=0 skips the video captures.
# CV_EXPLORE_EFFECTS=1 makes the `effects` phase build cv-app again with
# `--features effects` under target/ui-explore-effects (a significant one-time
# build cost) and capture the `effects` scene plus the normal canary with
# CV_EFFECTS=1. The canary capture scripts a fresh palette-driven `Boris:
# Build site`; the fixture engine finishes it immediately, and the compositor
# starts the build glow's one-shot clock when the new slot first paints. No
# scripted fixture currently triggers a fresh publish result, so publish
# sparkles remain outside this pass.
#
# Interact tree evidence: transient input tracks live on the exported
# top-level `elements` entries as numeric `hover`/`press` fields (and keyboard
# focus as `focused`/`focusVisible`). The accessibility dump does not carry
# those transient tracks, so check `elements` before calling a capture empty.
set -u

case "$(uname -s)" in
  Darwin) OS=macos ;;
  Linux) OS=linux ;;
  MINGW*|MSYS*|CYGWIN*) OS=windows ;;
  *) OS=other ;;
esac
ROOT=$(pwd)
if [ ! -d "$ROOT/crates/cv-app" ]; then echo "run this from the capture-vector repo root" >&2; exit 2; fi
case "${1:-headless}" in
  pack) ;;
  *) if ! scripts/check-rune-pin.sh; then exit 1; fi ;;
esac
OUT="$ROOT/target/ui-explore/$OS"
# Debug on purpose: release builds of cv-app leave out Rune's capture flags.
BIN="${CARGO_TARGET_DIR:-$ROOT/target}/debug/cv-app"
if [ -f "$BIN.exe" ]; then BIN="$BIN.exe"; fi
case "${1:-headless}" in
  rune|pack) ;;
  *) if [ ! -f "$BIN" ]; then echo "build first: cargo build -p cv-app" >&2; exit 2; fi ;;
esac
mkdir -p "$OUT"/env "$OUT"/scenes "$OUT"/interact "$OUT"/sizes "$OUT"/motion "$OUT"/native "$OUT"/rune "$OUT"/scripts "$OUT"/logs

# Semantic prefix of the one audit finding row the audit interaction drives.
# The key ends in a content fingerprint that drifts with fixture content.
AUDIT_ROW_PREFIX='row-SEO-META-DESCRIPTION|page:index|'

now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time*1000' 2>/dev/null || echo $(( $(date +%s) * 1000 )); }

# run PHASE LABEL CMD...: log the output, record exit code and wall time, keep going.
run() {
  local phase=$1 label=$2; shift 2
  local t0 code
  t0=$(now_ms)
  echo "== $label" >>"$OUT/logs/$phase.log"
  "$@" >>"$OUT/logs/$phase.log" 2>&1
  code=$?
  printf '%s\t%s\t%s\t%s\n' "$phase" "$label" "$code" "$(( $(now_ms) - t0 ))" >>"$OUT/runs.tsv"
  if [ "$code" -ne 0 ]; then echo "  FAILED ($code): $label (see logs/$phase.log)" >&2; fi
  return 0
}

write_scripts() {
  # Pointer pass over the Pages mailbox: hover, press, select, follow.
  cat >"$OUT/scripts/pointer.json" <<'JSON'
[
  {"t": 0.3, "type": "move", "key": "rail-research"},
  {"t": 0.8, "type": "mark", "name": "hover-rail"},
  {"t": 2.0, "type": "mark", "name": "hover-rail-long"},
  {"t": 2.2, "type": "down", "key": "rail-pages"},
  {"t": 2.3, "type": "mark", "name": "press-rail"},
  {"t": 2.4, "type": "up", "key": "rail-pages"},
  {"t": 2.6, "type": "move", "key": "nav-orphans"},
  {"t": 3.1, "type": "mark", "name": "hover-nav"},
  {"t": 3.3, "type": "move", "key": "row-guides/publishing.md"},
  {"t": 3.8, "type": "mark", "name": "hover-row"},
  {"t": 4.0, "type": "down", "key": "row-guides/publishing.md"},
  {"t": 4.1, "type": "mark", "name": "press-row"},
  {"t": 4.2, "type": "up", "key": "row-guides/publishing.md"},
  {"t": 4.7, "type": "mark", "name": "selected-row"},
  {"t": 4.9, "type": "move", "key": "status"},
  {"t": 5.4, "type": "mark", "name": "hover-status"},
  {"t": 5.6, "type": "move", "key": "follow-link"},
  {"t": 6.1, "type": "mark", "name": "hover-button"},
  {"t": 6.3, "type": "down", "key": "follow-link"},
  {"t": 6.4, "type": "mark", "name": "press-button"},
  {"t": 6.5, "type": "up", "key": "follow-link"},
  {"t": 7.0, "type": "mark", "name": "after-follow"},
  {"t": 7.2, "type": "mark", "name": "end"}
]
JSON
  # Keyboard pass: focus rings, list navigation, mailbox switching.
  # After the mailbox round-trip the selection is outside the visible Pages
  # rows. The two final ArrowDowns walk back onto guides/publishing.md, whose
  # long relations field has the cheapest disclosure chevron for F6 to focus.
  cat >"$OUT/scripts/keyboard.json" <<'JSON'
[
  {"t": 0.3, "type": "key", "name": "Tab"},
  {"t": 0.6, "type": "mark", "name": "tab-1"},
  {"t": 0.8, "type": "key", "name": "Tab"},
  {"t": 1.1, "type": "mark", "name": "tab-2"},
  {"t": 1.3, "type": "key", "name": "Tab"},
  {"t": 1.6, "type": "mark", "name": "tab-3"},
  {"t": 1.8, "type": "key", "name": "Tab"},
  {"t": 2.1, "type": "mark", "name": "tab-4"},
  {"t": 2.3, "type": "key", "name": "ArrowDown"},
  {"t": 2.6, "type": "mark", "name": "arrow-down"},
  {"t": 2.8, "type": "key", "name": "2", "cmd": true},
  {"t": 3.3, "type": "mark", "name": "mailbox-2"},
  {"t": 3.5, "type": "key", "name": "1", "cmd": true},
  {"t": 4.0, "type": "mark", "name": "mailbox-1"},
  {"t": 4.2, "type": "key", "name": "ArrowDown"},
  {"t": 4.4, "type": "key", "name": "ArrowDown"},
  {"t": 4.6, "type": "key", "name": "F6"},
  {"t": 5.1, "type": "mark", "name": "f6-focus"},
  {"t": 5.3, "type": "mark", "name": "end"}
]
JSON
  # Command palette: open (mid-animation and settled), filter, arrow, close.
  cat >"$OUT/scripts/palette.json" <<'JSON'
[
  {"t": 0.3, "type": "key", "name": "k", "cmd": true},
  {"t": 0.36, "type": "mark", "name": "opening"},
  {"t": 0.9, "type": "mark", "name": "open"},
  {"t": 1.0, "type": "type", "text": "go"},
  {"t": 1.5, "type": "mark", "name": "typed"},
  {"t": 1.7, "type": "key", "name": "ArrowDown"},
  {"t": 2.0, "type": "mark", "name": "arrow"},
  {"t": 2.2, "type": "key", "name": "Escape"},
  {"t": 2.26, "type": "mark", "name": "closing"},
  {"t": 2.8, "type": "mark", "name": "closed"},
  {"t": 3.0, "type": "mark", "name": "end"}
]
JSON
  # Effects pass: run one fresh build through the palette, then capture the
  # new build glow while its one-shot is alive.
  cat >"$OUT/scripts/effects.json" <<'JSON'
[
  {"t": 0.3, "type": "key", "name": "k", "cmd": true},
  {"t": 0.6, "type": "type", "text": "build site"},
  {"t": 1.0, "type": "key", "name": "Enter"},
  {"t": 1.4, "type": "mark", "name": "build-glow"},
  {"t": 3.0, "type": "mark", "name": "end"}
]
JSON
  # The audit-row-key finder. Written into the evidence archive on purpose:
  # reviewers can see exactly how the audit interaction target was derived.
  cat >"$OUT/scripts/find_audit_row_key.py" <<'PYEOF'
#!/usr/bin/env python3
"""find_audit_row_key.py TREE_JSON PREFIX OUT_FILE — written by ui-explore.sh.

Collect element keys (every string value of a "key" property, in both the
elements list and the accessibility tree) that start with PREFIX, dedupe
them, and require exactly one distinct match. On success the key is written
to OUT_FILE and printed, exit 0. Zero or multiple distinct matches — or an
unreadable/invalid tree — are harness/data failures: exit 65 (EX_DATAERR),
a code cv-app does not use, so the runs.tsv line cannot be mistaken for an
application regression.
"""
import json
import sys


def collect_keys(node, out):
    if isinstance(node, dict):
        for name, value in node.items():
            if name == "key" and isinstance(value, str):
                out.append(value)
            else:
                collect_keys(value, out)
    elif isinstance(node, list):
        for item in node:
            collect_keys(item, out)


def main():
    if len(sys.argv) != 4:
        print("usage: find_audit_row_key.py TREE_JSON PREFIX OUT_FILE", file=sys.stderr)
        return 2
    tree_path, prefix, out_path = sys.argv[1], sys.argv[2], sys.argv[3]
    try:
        with open(tree_path, "r", encoding="utf-8") as handle:
            tree = json.load(handle)
    except Exception as err:
        print(
            "harness error: cannot parse %s as a scene tree (%s); "
            "the audit key-tree capture above is the app-side evidence" % (tree_path, err),
            file=sys.stderr,
        )
        return 65
    keys = []
    collect_keys(tree, keys)
    matches = sorted({key for key in keys if key.startswith(prefix)})
    if len(matches) == 1:
        with open(out_path, "w", encoding="utf-8") as handle:
            handle.write(matches[0] + "\n")
        print("audit row key: %s" % matches[0])
        return 0
    if not matches:
        print(
            "harness error: no element key in %s starts with '%s'; the audit "
            "scene exposes no such finding row (data or scene drift), so the "
            "audit interaction has no target" % (tree_path, prefix),
            file=sys.stderr,
        )
    else:
        print(
            "harness error: %d distinct element keys in %s start with '%s' "
            "(expected exactly one): %s" % (len(matches), tree_path, prefix, ", ".join(matches)),
            file=sys.stderr,
        )
    return 65


if __name__ == "__main__":
    sys.exit(main())
PYEOF
}

# write_audit_script ROW_KEY: the audit pass targets one finding row whose key
# carries a content fingerprint, so the script is written only after the key
# is derived from a live audit scene tree (or overridden) in phase_interact.
write_audit_script() {
  local row_key=$1
  cat >"$OUT/scripts/audit.json" <<JSON
[
  {"t": 0.3, "type": "move", "key": "$row_key"},
  {"t": 0.8, "type": "mark", "name": "hover-row"},
  {"t": 1.0, "type": "click", "key": "$row_key"},
  {"t": 1.6, "type": "mark", "name": "selected-row"},
  {"t": 1.8, "type": "move", "key": "nav-pack:seo-core"},
  {"t": 2.3, "type": "mark", "name": "hover-nav"},
  {"t": 2.5, "type": "move", "key": "rail-audit"},
  {"t": 3.0, "type": "mark", "name": "hover-rail"},
  {"t": 3.2, "type": "mark", "name": "end"}
]
JSON
}

phase_env() {
  echo "env"
  {
    echo "os=$OS"
    uname -srm
    case $OS in
      macos)
        sw_vers
        sysctl -n machdep.cpu.brand_string hw.memsize
        system_profiler SPDisplaysDataType 2>/dev/null | grep -E 'Chipset Model|Type:|Metal|Resolution|UI Looks like|Vendor|Cores' ;;
      linux)
        grep PRETTY_NAME /etc/os-release
        echo "session=${XDG_SESSION_TYPE:-unset} desktop=${XDG_CURRENT_DESKTOP:-unset}"
        if command -v lspci >/dev/null; then lspci | grep -iE 'vga|3d|display'; fi
        if command -v vulkaninfo >/dev/null; then vulkaninfo --summary 2>/dev/null | grep -E 'deviceName|deviceType|driverName|driverInfo|apiVersion'; fi ;;
      windows)
        cmd //c ver
        powershell -NoProfile -Command "Get-CimInstance Win32_VideoController | Format-List Name,DriverVersion,VideoModeDescription" ;;
    esac
    rustc -V
    cargo -V
    echo "repo=$(git rev-parse HEAD)"
    echo "rune=$(git -C vendor/rune rev-parse HEAD)"
    if command -v ffmpeg >/dev/null; then ffmpeg -version | head -1; else echo "ffmpeg=absent"; fi
    "$BIN" --version
  } >"$OUT/env/system.txt" 2>&1
  "$BIN" --build-info >"$OUT/env/build-info.json" 2>&1
  "$BIN" --list-scenes 2>&1 | tr -d '\r' >"$OUT/env/scenes.txt"
  RUNE_GPU_LOG=1 "$BIN" --scene canary --snap "$OUT/env/gpu-probe.png" >"$OUT/env/gpu.txt" 2>&1
  echo "  $(grep -m1 'rune: GPU' "$OUT/env/gpu.txt" || echo 'no GPU line; see env/gpu.txt')"
}

phase_scenes() {
  echo "scenes (every scene in --list-scenes)"
  local s
  for s in $(cat "$OUT/env/scenes.txt"); do
    run scenes "$s" "$BIN" --scene "$s" --snap "$OUT/scenes/$s.png" --tree "$OUT/scenes/$s.tree.json"
  done
}

# marks SCENE SCRIPT MARK...: a snap and a tree at each mark, then a motion trace
# (and a video when ffmpeg is on PATH).
marks() {
  local scene=$1 name=$2 m; shift 2
  local script="$OUT/scripts/$name.json"
  for m in "$@"; do
    run interact "$name $m" "$BIN" --scene "$scene" --script "$script" --at "mark:$m" \
      --snap "$OUT/interact/$name.$m.png" --tree "$OUT/interact/$name.$m.tree.json"
  done
  run interact "$name trace" "$BIN" --scene "$scene" --script "$script" --trace "$OUT/motion/$name.trace.jsonl"
  if [ "${CV_EXPLORE_VIDEO:-1}" = 1 ] && command -v ffmpeg >/dev/null; then
    run interact "$name video" "$BIN" --scene "$scene" --script "$script" --pointer --keys --video "$OUT/motion/$name.mp4"
  fi
}

# resolve_audit_row_key: print the one audit finding row key on stdout, or
# nothing when it cannot be derived. CV_AUDIT_ROW_KEY wins for debugging.
# Otherwise capture a fresh audit scene tree in this same interact run (so a
# standalone `interact` phase does not depend on a prior scenes run) and
# derive the key from it. Both steps go through `run`, so a missing tree is
# an app failure in runs.tsv while a zero/multiple match is the derivation
# step's own harness failure (exit 65); either way the audit marks are
# skipped rather than run against a stale hard-coded fingerprint.
resolve_audit_row_key() {
  if [ -n "${CV_AUDIT_ROW_KEY:-}" ]; then
    echo "== audit row key: CV_AUDIT_ROW_KEY override, derivation skipped" >>"$OUT/logs/interact.log"
    printf '%s\n' "$CV_AUDIT_ROW_KEY"
    return 0
  fi
  local tree="$OUT/interact/audit.keytree.json" keyfile="$OUT/interact/audit-row-key.txt"
  # Remove both first: a leftover from a previous run must never be read as
  # this run's capture or derivation.
  rm -f "$tree" "$keyfile"
  run interact "audit key-tree" "$BIN" --scene audit --tree "$tree"
  if [ -s "$tree" ]; then
    run interact "audit derive-row-key" python3 "$OUT/scripts/find_audit_row_key.py" \
      "$tree" "$AUDIT_ROW_PREFIX" "$keyfile"
  else
    echo "== audit derive-row-key skipped: key-tree capture wrote no tree (app failure above)" >>"$OUT/logs/interact.log"
  fi
  if [ -s "$keyfile" ]; then cat "$keyfile"; fi
}

phase_interact() {
  echo "interact (hover, press, focus, palette)"
  marks pages pointer hover-rail hover-rail-long press-rail hover-nav hover-row press-row selected-row hover-status hover-button press-button after-follow
  marks pages keyboard tab-1 tab-2 tab-3 tab-4 arrow-down mailbox-2 mailbox-1 f6-focus
  marks pages palette opening open typed arrow closing closed
  local row_key
  row_key=$(resolve_audit_row_key)
  if [ -n "$row_key" ]; then
    echo "  audit row key: $row_key"
    write_audit_script "$row_key"
    marks audit audit hover-row selected-row hover-nav hover-rail
  else
    echo "  audit row key unresolved; skipping audit marks (see logs/interact.log and runs.tsv; exit 65 there is harness/data drift, not an app regression)" >&2
  fi
}

phase_sizes() {
  echo "sizes (window sizes, device scales, title-bar overlap)"
  local size scale s
  for s in pages audit-detail; do
    for size in 960x640 1440x900 1920x1200; do
      run sizes "$s $size" "$BIN" --scene "$s" --size "$size" \
        --snap "$OUT/sizes/$s.$size.png" --tree "$OUT/sizes/$s.$size.tree.json"
    done
  done
  for scale in 1 1.5; do
    run sizes "pages scale $scale" "$BIN" --scene pages --scale "$scale" --snap "$OUT/sizes/pages.scale$scale.png"
  done
  run sizes "pages chrome" "$BIN" --scene pages --chrome --snap "$OUT/sizes/pages.chrome.png"
}

phase_effects() {
  if [ "${CV_EXPLORE_EFFECTS:-0}" != 1 ]; then
    echo "effects captures are opt-in: rerun as CV_EXPLORE_EFFECTS=1 bash scripts/ui-explore.sh effects" >&2
    exit 2
  fi
  echo "effects (opt-in signature moments; the first feature build is slow)"
  local fxroot="$ROOT/target/ui-explore-effects"
  local fxbin="$fxroot/debug/cv-app"
  if [ -f "$fxbin.exe" ]; then fxbin="$fxbin.exe"; fi
  mkdir -p "$OUT/effects"
  # The stamp proves this run's feature build succeeded; never capture with a
  # stale binary after a failed rebuild.
  rm -f "$OUT/effects/build-ok.stamp"
  run effects "build cv-app --features effects" sh -c \
    'CARGO_TARGET_DIR="$1" cargo build -p cv-app --locked --features effects && touch "$2"' \
    sh "$fxroot" "$OUT/effects/build-ok.stamp"
  if [ ! -f "$OUT/effects/build-ok.stamp" ]; then
    echo "  effects feature build failed; captures skipped (see logs/effects.log and runs.tsv)" >&2
    return 0
  fi
  run effects "scene aurora build-glow" env CV_EFFECTS=1 "$fxbin" --scene effects --at 0.3 \
    --snap "$OUT/effects/scene.png" --tree "$OUT/effects/scene.tree.json"
  run effects "canary live build-glow" env CV_EFFECTS=1 "$fxbin" --scene canary \
    --script "$OUT/scripts/effects.json" --at mark:build-glow \
    --snap "$OUT/effects/canary-live-build-glow.png" --tree "$OUT/effects/canary-live-build-glow.tree.json"
}

phase_native() {
  echo "native 1/3 and 2/3: a real window replays the pointer script, then the palette script."
  echo "Hands off the mouse. Close the window (or press Ctrl+C here) after rune-script-done."
  local name tmp code
  for name in pointer palette; do
    RUNE_GPU_LOG=1 "$BIN" --scene pages --window-script "$OUT/scripts/$name.json" \
      --native --trace "$OUT/native/$name.trace.jsonl" 2>&1 | tee "$OUT/native/$name.log"
    code=${PIPESTATUS[0]}
    echo "exit=$code" >>"$OUT/native/$name.log"
  done
  tmp=$(mktemp -d)
  cp -R fixtures/corpus-src/happy "$tmp/happy"
  echo "native 3/3: the app opens on a scratch copy of the happy corpus with the editor."
  echo "Use it with the real mouse: hover rows, buttons and the rail, open the palette (Ctrl+K,"
  echo "Cmd+K on macOS), type in the editor, save (Ctrl+S / Cmd+S). Save screenshots of the main"
  echo "window and the editor into $OUT/native/, then close both windows."
  CV_EDIT=content/index.md RUNE_GPU_LOG=1 CV_LOG=info CV_LOG_FILE="$OUT/native/editor.cv-log.jsonl" \
    "$BIN" --project "$tmp/happy" 2>&1 | tee "$OUT/native/editor.log"
  code=${PIPESTATUS[0]}
  echo "exit=$code" >>"$OUT/native/editor.log"
  rm -rf "$tmp"
}

phase_rune() {
  echo "rune demos (blur, glass, liquid metal, kit components); the first build is slow"
  local r="$OUT/rune" s
  (
    cd vendor/rune || exit 1
    run rune "build" cargo build --release --locked -p site-scenes -p frosted-bar -p kit-gallery
    local bin="${CARGO_TARGET_DIR:-$ROOT/vendor/rune/target}/release"
    run rune "site-scenes" "$bin/site-scenes" --out "$r"
    for s in default strong plain; do
      if [ "$s" = default ]; then
        run rune "frosted-bar" "$bin/frosted-bar" --snap "$r/frosted-bar.png"
      else
        run rune "frosted-bar $s" "$bin/frosted-bar" --scene "$s" --snap "$r/frosted-bar.$s.png"
      fi
    done
    for s in ui-button--all-states ui-icon-button--all-states ui-tooltip--simple ui-menu--basic ui-toast--all-examples ui-switch--states ui-text-input--states; do
      run rune "kit $s" "$bin/kit-gallery" --scene "$s" --snap "$r/kit.$s.png"
    done
  )
}

print_upload_reminder() {
  echo ""
  echo "UPLOAD REQUIRED — local archives are not evidence until they are attached."
  echo "Attach these .tar.gz files to the issue (GitHub rejects .tgz):"
  ls -l "$ROOT/target/ui-explore-$OS-"*.tar.gz
  echo "If a .tar.gz copy is ever missing, recreate it byte-identically with:"
  printf '%s\n' '  for f in target/ui-explore-'"$OS"'-*.tgz; do cp -p "$f" "${f%.tgz}.tar.gz"; done'
  echo "After attaching, verify every user-attachments URL returns HTTP 200:"
  printf '%s\n' '  code=$(curl -L -sS -o /dev/null -w "%{http_code}" "PASTE_USER_ATTACHMENTS_URL"); [ "$code" = 200 ] || echo "BAD upload HTTP $code"'
  echo "Record these sha256 values beside the links, and compare them after download:"
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$ROOT/target" && sha256sum ui-explore-"$OS"-*.tar.gz)
  else
    (cd "$ROOT/target" && shasum -a 256 ui-explore-"$OS"-*.tar.gz)
  fi
}

phase_pack() {
  echo "pack"
  # The issue is public: replace home-directory paths in every text output.
  CV_SCRUB_A="${HOME:-}" CV_SCRUB_B="${USERPROFILE:-}" find "$OUT" -type f \
    \( -name '*.txt' -o -name '*.log' -o -name '*.json' -o -name '*.jsonl' -o -name '*.tsv' \) \
    -exec perl -pi -e '
      BEGIN {
        my %seen;
        @p = sort { length($b) <=> length($a) } grep { length && !$seen{$_}++ }
          map { my $f = $_; (my $e = $f) =~ s/\\/\\\\/g; (my $s = $f) =~ s/\\/\//g; ($f, $e, $s) }
          grep { length } @ENV{qw(CV_SCRUB_A CV_SCRUB_B)};
      }
      for my $p (@p) { s/\Q$p\E/~/g }' {} +
  local me="${USER:-${USERNAME:-}}"
  if [ -n "$me" ] && grep -rIl -- "$me" "$OUT" >/dev/null 2>&1; then
    echo "  check before upload: these files still contain '$me':"
    grep -rIl -- "$me" "$OUT" | head -20
  fi
  (
    cd "$ROOT/target/ui-explore" || exit 1
    find "$OS" -type f ! -name '*.png' ! -name '*.mp4' ! -name '*.mov' >data.list
    find "$OS" -type f \( -name '*.png' -o -name '*.mp4' -o -name '*.mov' \) ! -path "$OS/rune/*" ! -path "$OS/native/*" >media.list
    find "$OS/rune" "$OS/native" -type f \( -name '*.png' -o -name '*.mp4' -o -name '*.mov' \) >extra.list
    tar -czf "../ui-explore-$OS-data.tgz" -T data.list
    tar -czf "../ui-explore-$OS-media.tgz" -T media.list
    if [ -s extra.list ]; then tar -czf "../ui-explore-$OS-extra.tgz" -T extra.list; fi
    rm -f data.list media.list extra.list
  )
  local f
  for f in "$ROOT/target/ui-explore-$OS-"*.tgz; do
    [ -e "$f" ] || continue
    cp -p "$f" "${f%.tgz}.tar.gz"
  done
  ls -l "$ROOT/target/ui-explore-$OS-"*.tgz "$ROOT/target/ui-explore-$OS-"*.tar.gz
  echo "GitHub takes files up to 25 MB each; split media as the Linux run did when needed."
  print_upload_reminder
}

write_scripts
case "${1:-headless}" in
  headless)
    phase_env
    phase_scenes
    phase_interact
    phase_sizes
    if [ "${CV_EXPLORE_EFFECTS:-0}" = 1 ]; then phase_effects; fi
    ;;
  env|scenes|interact|sizes|effects|native|rune|pack) "phase_$1" ;;
  *) echo "usage: bash scripts/ui-explore.sh [headless|native|rune|pack|env|scenes|interact|sizes|effects]" >&2; exit 2 ;;
esac
echo "done: $OUT"
