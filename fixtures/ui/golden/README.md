# UI goldens

Two kinds, one contract each:

| Kind | Where | Gate | Produced by |
|---|---|---|---|
| Element-tree + layout JSON | `tree/<scene>.{tree,layout}.json` | **cross-OS** (Linux, macOS, Windows) | `cargo test -p cv-app --test goldens` — in-process `rune::Runtime`, no GPU |
| PNG | `png/<scene>.png` | canonical rasterizer only: Linux + Lavapipe | `scripts/check-ui-png.sh` — `cv-app --scene <s> --snap`; `pages-f6-focus` adds scripted F6 input |

Most PNGs are resting named scenes. `png/pages-f6-focus.png` is the scripted
exception: the gate sends F6 in the `pages` scene, verifies that exactly one
exported element is focused and that `field-relations-expand` reports visible
focus, then compares the painted ring. The ring is ~0.02% of the full frame —
below any sane whole-image noise budget — so the pixel diff runs on a padded
crop around the focused control (`xtask png-diff --crop`), with the crop rect
derived from the same capture's tree.

Scenes are named in `crates/cv-app/src/lib.rs` (`SCENES`): `canary`
(StubEngine replays `fixtures/captures/happy/watch/session.ndjson`),
`pages-5k` (5,000-row virtualized list), `palette`, `light`
(light + reduced motion), and one per degraded state: `engine-absent`,
`version-mismatch`, `watch-dead`, `store-corrupt`; `content-only`
replays `fixtures/captures/content-only/watch/session.ndjson`, whose
non-recoverable first build (`ELAYOUT`) the banner names. `workspace.{tree,layout}`
is not a scene: `crates/cv-app/tests/workspace.rs` opens a temp copy of
`happy` as a real workspace (no engine) and pins its rail without Demo;
bless it with `CV_BLESS=1 cargo test -p cv-app --test workspace`. Scripted input
(`key:`, `click:`, `cmd:` steps) lives in `cv_widgets::harness::Harness`.

Tree JSON is built from `Runtime::elements()` (layout + retained tree)
and `Runtime::presented_pose`. It never reads GPU output, so it must be
byte-identical on every OS. Floats are rounded to 0.1pt.

### Platform keycaps

Shared captures deliberately use macOS keycaps. `cv_widgets::app::setup`
pins `KeyPlatform::Mac` only when `rune::is_headless()` is true. The
in-process `Harness`, `editor::runtime`, and editor scene runner also pin
macOS. A Linux headless palette showing `⌘` is therefore expected.

Ordinary native app and editor windows leave the pin unset.
`cv_widgets::keys` then uses `KeyPlatform::current()`: macOS uses `⌘`,
while Linux and Windows use `Ctrl`. Palette rows, command buttons, and
editor command tooltips share this selection.

The `cv-widgets` integration tests `keycaps`, `keycaps_windows`, and
`keycaps_native` check those real views in separate processes. The first
two pin Linux and Windows. The native suite leaves the pin unset and
expects the build target's labels. Separate processes prevent the
first-wins `OnceLock` from mixing platforms or inheriting a golden pin.
All three suites run in the existing three-OS workspace CI job.

Run them with
`cargo test -p cv-widgets --test keycaps --test keycaps_windows --test keycaps_native --locked`.
These tests verify rendered text and tooltips without a display. They do
not verify native window painting or OS keyboard-event delivery. See
[`spike/FINDINGS.md`](../../../spike/FINDINGS.md) for recorded platform runs.

### Tree schema 2

Every node has `path`, `rect` and `opacity`. The other fields appear only
when they differ from the default, so a styling change shows up as added
or changed lines:

| Field | Meaning |
|---|---|
| `key`, `role`, `label`, `text` | Identity and content (schema 1). |
| `help` | Tooltip and accessibility help (`El::help`). |
| `fill`, `color` | Fill and text colour as `#rrggbbaa`, when not transparent (schema 1). |
| `radius` | Corner radius in points, when not 0. |
| `shadows` | `El::box_shadow` layers at their presented geometry: `[x, y, blur, spread, "#rrggbbaa", inset]`. Only on keyed nodes whose keyed path segments are unique, since Rune looks poses up by key. |
| `scale` | Effective uniform scale to 0.01, when not 1 (press scale, presence). |
| `hover`, `press` | Hover and press track amounts, when above 0. Resting goldens never have them; harness tests use `Harness::hover` and `Harness::hold`. |
| `focused`, `focus_visible` | Keyboard focus, and whether its ring shows. |
| `selected` | A selected list, tree or table item (`El::focus_selected`). |

Borders, gradients, outlines, blur and layer opacity (how a disabled kit
button dims) are not in `ElementInfo`, so they stay PNG-gated (Linux +
Lavapipe); test disabled controls through the accessibility tree. Gating them in JSON needs Rune to
expose them first.

Layout JSON (`<scene>.layout.json`) is still schema 1: keyed rects only.

## Bless

1. Change the UI; run the gate. A JSON mismatch writes
   `tree/<name>.actual.json` (gitignored) next to the golden; a PNG
   mismatch leaves the render in `target/ui/<scene>.png`.
2. Inspect: `diff tree/<name>.json tree/<name>.actual.json`; for PNGs
   open both and run `cargo run -p xtask -- png-diff <a> <b>`.
3. Bless: `CV_BLESS=1 cargo test -p cv-app --test goldens` and/or
   `CV_BLESS=1 scripts/check-ui-png.sh` (Linux + Lavapipe only).
   Without a Linux + Lavapipe machine, use CI's renders: on a PNG
   mismatch the ubuntu job uploads the `ui-png-lavapipe` artifact
   (`gh run download <run-id> -n ui-png-lavapipe -D target/ui-ci`).
   Review each changed scene, then copy `<scene>.png` over
   `png/<scene>.png`; `effects.fx.png` is `png/effects.png`, and
   `canary.fx.png` is only checked against `png/canary.png`.
4. Commit goldens in the same commit as the UI change, with one line per
   changed scene saying why.

## Reviewer

Golden changes need review by the **L2 shell lane owner** and approval
by the **integrator** (`@drawmeanelephant`) — they are the named visual
diff reviewers. PNG goldens are never blessed from macOS/Windows or a
hardware GPU; tree/layout goldens blessed anywhere must pass on all three
OSes in CI before merge.
