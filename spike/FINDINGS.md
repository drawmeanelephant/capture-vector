# Wave 0 — Rune capability probe findings

Run: 2026-11-23, macOS aarch64, rustc 1.100. Probe: `spike/rune-probe` against
rune `dev` @ `2a59b0f95b82972478a497c42151dbcb3ca5c69f` (vendored at `spike/vendor/rune`).

## PROVEN (ran, artifacts exist)

| Spec assumption | Result |
|---|---|
| Headless `Runtime` + scripted input | PASS — `Runtime::new`/`frame`/`find`/`pointer_down`/`pointer_up`; pointer drove a real handler mutation. `tests/probe.rs` |
| `Runtime::elements()` element tree | PASS — `ElementInfo` carries `key`, `role`, `text`, `rect`, `opacity`, focus/exiting flags. The in-process assertion surface the spec needs. |
| Virtualized 5,000-row list | PASS — `El::virtual_rows::<S>(count, est_h, key_fn, build_fn)`; element tree showed bounded mounted rows of 5000. API calls `virtualize` internally; doc example also shows `.virtualize()` + `.growth(GrowthSpec)` alone. |
| `--snap` PNG headless render | PASS — real GPU render, 1800×1200 RGBA (scale 2.0), gpu init ~213ms, 84 draw instances. |
| `--tree` element-tree JSON | PASS — keys + roles + names + bounds, incl. accessibility roles/states. This is the 3-OS golden gate. |
| `--scene` canned-state switching | PASS — `AppSpec::scenes` populated 2 findings + "5000 rows" label into the snap/tree run. |
| `&mut State` + wake/drain state model | PASS — handler took `&mut S`, mutated, next `frame()` reflected it. Confirms `cv-core`'s sync/channel-sink port choice. |

## CRITICAL SPEC CORRECTION — rune cannot be a git dependency

`cargo fetch` on `rune = { git = "...", rev = "..." }` fails:
`rune-text` needs `parley_engine` feature `line-dictionaries`; crates.io
`parley_engine 0.12.0` lacks it. Rune's own root `Cargo.toml` says it plainly:

> "a dependency's `[patch]` doesn't apply to the workspace that depends on it.
> An app that builds Rune patches it too."

Vendored forks required at `<rune>/vendor/`: `parley_engine`, `winit`, `wgpu-hal`,
`sctk-adwaita`, `accesskit_windows`, `accesskit_macos`.

**Prescription (tested, works):** vendor rune as a submodule (or copied tree) at
`vendor/rune`, depend by `path`, and replicate the six-entry `[patch.crates-io]`
block. `xtask` should own the pin (clone/checkout at `MANIFEST.toml`'s rev) so
lanes and CI don't each improvise the checkout.

## CURRENT PLATFORM EVIDENCE

Evidence recorded below:

- `rune_kit::markdown::Markdown` — **PROVEN 2026-11-23 (Linux)**.
- Multi-window — **PROVEN on macOS (2026-11-23) and Linux X11
  (2026-11-24)** using real native windows.
- IME composition — **US dead-key native path proven on macOS
  (2026-11-23)** and **ibus/anthy composition proven on Linux X11
  (2026-11-24)**.
- `rune-ref` — **PROBED 2026-11-23 (Linux)**: headless and reproducible,
  but not a drop-in Lavapipe replacement.
- Migration adoption GUI/copy/provenance path — **OPERATOR-REPORTED for
  one scripted native Linux X11/llvmpipe pass (2026-11-27)** using real
  pinned `boris/0.9.0` and `boris-migration-lab/0.8.1`. Artifact-backed
  reproduction is still required before the detailed GUI/copy claims are
  independent repository evidence; see the dated entry at the end of this
  file.
- Issue #90 cross-OS `ui-explore` matrix — **CLOSED with caveats
  (2026-11-30)**. Linux has public artifact-backed interact trees; macOS and
  Windows are text-only because their archives were never uploaded. See the
  dated entry at the end of this file before citing platform evidence.

Still unproven or narrow:

- Windows native multi-window behavior beyond the one WARP VM pass recorded
  for #90, plus IME composition and dirty-close behavior. The #420 collector
  makes this repeatable, but it is not completed evidence until a workflow
  artifact is linked and read.
- macOS broader Japanese input replay and candidate-window placement.
- `TextEdit::rich` decorations — rune-edit compiles with `typing_tests`;
  no typed probe has been written.
- Linux beyond the recorded X11 evidence: Wayland, hardware-GPU diversity,
  distribution differences, native portal dialogs, and physical-machine
  behavior. Linux evidence is real, but it is not yet a support matrix.

## 2026-11-23 — issue #26 macOS native probes

Run on macOS aarch64, Darwin 27.3.0, rustc 1.100.0, rune `2a59b0f`.
The vendored Rune checkout was clean at that pin.
Probe: `python3 spike/macos-probe/run.py`.
The foreground run completed with **9 PASS checks**.
`cargo test -p cv-widgets --test editor --locked` passed **19 tests**.

The probe uses the real `cv-app`, an isolated copy of the happy corpus,
native accessibility actions, and generated macOS keyboard events.
It does not use `Runtime::ime` or `--window-script` for the IME check.
An independent AppKit `NSTextView` supplies the US Escape comparison.

| Native behavior | Observed result |
|---|---|
| Primary and editor windows | Both native windows open |
| US Option+E composition | `caf` stays committed during preedit; E commits `café` |
| US Escape during a dead key | Both Cocoa and Capture Vector produce `caf´`; subsequent typing works |
| Dirty native title-bar close | Editor reopens over the same edits with the confirmation controls |
| Keep editing | Prompt disappears; unsaved text survives |
| Save and close | Exact edited UTF-8 text reaches the copied file; editor closes |
| Pinned reading companion | Primary selection changes without retargeting the companion |
| Same noun opened again | No duplicate native companion |
| Native close followed by reopen | A fresh companion opens without a stale handle |

Screenshots and accessibility trees are generated under `target/macos-probe`.
They are local evidence, not cross-OS goldens.
The initial editor screenshot also showed painted wikilink accents and underlines
on the happy corpus. This is a macOS paint observation, not a decoration parity gate.
The host's discovered Boris 0.8.2 binary produced the expected version-mismatch
banner; native editing and saving still worked. No engine pin changed.

### Japanese conversion: observed, not a repeatable gate

A separate native Kotoeri Romaji/Hiragana run kept the committed body at `caf`
through `kyou` and Space. Enter committed `caf教`.
The standard Cocoa control produced the same converted text in a separate run.
The native screenshot showed the marked candidate at the caret before commit.

Broader automated replay did not pass reliably.
Some runs lost foreground focus to Factory and stopped before sending another key.
Other runs after automatic input-source enablement produced Latin text in the
Cocoa control instead of the expected Hiragana. Those runs are not passes and
do not isolate a Capture Vector bug.
The unreliable optional replay was removed rather than added as a CI gate.
The original input source and temporarily enabled sources were restored.

Candidate-popup placement, Japanese cancellation, reconversion, and composition
across window changes remain unproven on macOS; Windows native window behavior
and IME remain unproven on that OS. No app or vendored Rune behavior changed
on the basis of these probes.
The [manual IME and Windows VM checklist](macos-probe/README.md) covers the remaining checks.

### 2026-11-24 — complementary lane: `rune --window-script` on real macOS windows

Same host, same pin, a different mechanism: `--window KEY --window-script`
replays scripted input on the wall clock into one real window (window keys:
`main`, `editor-<id>-<n>`; transcript:
`spike/macos-probe/window-script-transcript.log`).

- **Boot companion — PASS.** `CV_EDIT` produced two real windows
  (CGWindowList: main 1280x800, editor 1100x760).
- **Independent editor input — PASS.** Scripted tap on `editor-body`, typed
  text and cmd+S; the exact bytes landed in the corpus file on disk.
- **Post-boot companion — PASS.** Tap a Pages row + Enter opened a 560x640
  reading companion mid-run.
- **Palette "Close companion windows" — PASS.** The companion was retired.
- **Clean quit — PASS.** `NSRunningApplication.terminate()` exited the
  process; no `boris watch` orphans (none was spawned: PATH boris 0.8.2
  hits the version gate here).
- Scripted `{"type":"ime"}` events DO land (`core.ime()` runs on real
  windows — `Kind::Ime` is in `script_input`), but that only exercises the
  app's side; the OS input-method path still needs real keys, which is why
  `macos-probe/run.py` is the authoritative IME lane on macOS.
- A11y warnings reproduce identically on macOS (fm-* fields, editor-body).

## 2026-11-24 — issue #26 multi-window probe (Linux, real windows)

Driven on a live X desktop (`DISPLAY=:0`, debug cv-app, `CV_PROJECT=<happy
corpus> CV_EDIT=content/guides/getting-started.md`). All real winit windows,
no headless harness:

- Boot companion (`CV_EDIT`) opens beside the main window at launch — two real
  windows, both rendering.
- Windows take input independently: typed into the editor companion (buffer
  marked unsaved, live preview updated) and switched modules in the main
  window while the companion stayed open.
- Dirty-close: native close on an unsaved editor destroys the window host and
  reopens a fresh window carrying the same buffer + the Save/Discard/Keep
  prompt (the known rune `on_close`-can't-veto path). `Discard and close`
  then closes the window; the main window keeps running.
- Post-boot companion: palette `Open selection in companion window` on a Pages
  row opens a reader companion mid-run; closing it natively leaves the app
  alive.
- Quit: closing the main window exits the process; no orphaned `boris watch`
  or window hosts.

Side observations: the engine version gate works on a real launch (PATH boris
0.8.2 → degraded banner "found boris 0.8.2, want 0.9.0"). rune logs a11y
warnings for the editor's `fm-*` fields and `editor-body` — focusable text
fields with no screen-reader name (`El::label`/`labelled_by` missing).

Unproven on this OS: native portal folder dialog (GTK portal was present but
unexercised), IME, and the Windows/macOS window behaviors (per-OS surface
creation, WARP second-surface race).

## 2026-11-24 — issue #26 IME probe (Linux X11, ibus/anthy)

Probe: `spike/rune-probe/src/bin/ime_probe.rs`, a real rune window with a focused
`text_input`, logging every `TextEdit` state change and app-level `Ime` event to
`out/ime-probe.log`. Driven on the live X desktop (`DISPLAY=:0`) with
`XMODIFIERS=@im=ibus`, `ibus-daemon -x`, engine `anthy` (hiragana mode); keys sent
by `xdotool`. Screenshots: `out/ime-preedit.png`, `out/ime-committed.png`.

- **IME enable roundtrip — PASS.** Focusing the field fired `Ime::Disabled` then
  `Ime::Enabled` once the window had OS focus (`set_ime_allowed(true)` through
  XIM). The field never became editable to IME while unfocused.
- **Preedit — PASS.** Every keystroke arrived as `Preedit` with text + caret byte
  range + clause ranges: `n` → `に` → `にほ` → `にほんご`. Committed text never
  appeared during composition — the buffer stayed empty until commit.
- **Conversion — PASS.** Space rewrote the preedit in place (`にほんご` → `日本語`),
  still flagged `target: false` over the whole range. Clause granularity did not
  follow anthy's segments (one clause per event via XIM).
- **Commit — PASS.** Return inserted the composed text at the caret:
  `text="日本語お"`, `anchor=focus=12` (UTF-8 byte offsets, not chars).
- **Cancel — PASS.** Escape cleared the preedit (`preedit=""`, buffer untouched);
  an `Ime::Disabled` followed as the field re-armed the input context.
- **Keys during composition — PASS.** The IM consumed every key first; no raw
  ASCII leaked into the buffer mid-composition.

Environment gotchas (not rune defects, worth a setup note):

- A fresh XIM context's anthy engine started in direct (Latin) input mode, so the
  first `nihongo` committed as raw ASCII. Hiragana needed
  `gsettings set org.freedesktop.ibus.engine.anthy.common input-mode 0`
  (or Ctrl+J inside the field). Check the engine's mode before judging the app.
- ibus's engine scripts exec `python3`; the box's PATH python3 (3.12, no `gi`)
  silently kills engine startup — spawn the daemon with system python on PATH.
- **Committed CJK text renders as tofu (□).** The bundled font set has no CJK
  glyphs on this Linux box; the buffer is correct (log proves the codepoints) but
  the field and status line show boxes. Font fallback for CJK is unproven on
  Linux — flag for follow-up, alongside the a11y-name warnings noted earlier.

## 2026-11-23 — issue #26 Linux probes

Run on Linux x86_64, rustc 1.99.1, same rune rev. Probe:
`crates/cv-app/tests/probes.rs` (`cargo test -p cv-app --test probes -- --nocapture`);
part of `cargo test --workspace`. No network, display, GPU or Boris needed.

### `rune_kit::Markdown` in the real shell tree — PASS

The dogfood scene with the Pages module, nav `all`, and a page row selected mounts
`sketch-label` + the `sketch` scroller in the reading pane (`shell.rs`). The texts
under `sketch` are what a reader would expect for `guides/asides.md`: h1/h2/h3
headings, paragraphs with inline code, the fenced code body, a 5×2 GFM table, list
bullets (`•`), in document order. `getting-started.md` and the long
`guides/apex-markdown.md` gallery (374 text nodes) also render.

Expected divergences. They are asserted, not fixed, because Boris is authoritative:

| Construct | Sketch shows | Boris does |
|---|---|---|
| `[[target\|label]]` wikilinks | raw `[[…]]` text | resolves to a link |
| `{{include path}}` | raw marker text; fragment not expanded | inlines the fragment |
| `<Aside kind=…>` | tag lines dropped (CommonMark HTML block); body renders as plain paragraphs, no kind label or callout box | semantic callout |
| `<Details summary=…>` | same as Aside: no summary/disclosure (covered by `crates/cv-widgets/tests/parity.rs` on `fixtures/editor` `index.md`; no dogfood page uses Details) | `<details>` element |

Detail: inline code spans come out wrapped in U+202F (narrow no-break space) padding,
e.g. `"\u{202f}\u{202f}tip"`. Text assertions should match with `contains`.

### `rune-ref` as the PNG-golden rasterizer — WORKS, NOT A DROP-IN

`cv_widgets::reference` (feature `reference`, test-only) builds a
`rune_ref::Scene` from `Runtime::instances` (`Primitive::from_instance`, which needs
rune-ref's `gpu` feature), glyph atlas page 0, and `Runtime::clear_color()`. It then
renders on the scalar CPU oracle and encodes the PNG.

- **Headless:** yes. No wgpu device, window or display. `Scene::validate()` accepts
  `canary` (373 instances) and `pages` (1,417). Both are only rect + glyph kinds, on
  one atlas page, with no images or native surfaces.
- **Reproducible:** yes, within a machine. Two fresh `init()`→scene→render runs give
  identical BLAKE3 hashes. At scale 1: canary
  `33eadf7a79f637aa3d1c09004001225e7a0055a0da43fba26b856d8cad2ccbe7`, pages
  `666aa330159e009792071505f96727b278d83383457b94339c4362b69e5ecad0`. The
  design (strict f32, soft libm) targets cross-host bytes, but we haven't compared
  hashes across hosts.
- **Speed:** slow. With `opt-level = 3` for rune-ref in dev (root `Cargo.toml`), a
  1280×800 frame takes ≈4 s (canary) to ≈9 s (pages). At the `--snap` 2560×1600 size
  it takes ≈15 s to ≈32 s, compared with sub-second on Lavapipe.
- **Does not match the Lavapipe goldens.** With `CV_REF_SCALE=2`, `xtask png-diff
  --tolerance 8` against `fixtures/ui/golden/png` gives 1.34% (canary) and 3.40%
  (pages) of pixels differing. The gate allows 0.2%. The differences are translucent
  fills (the selected-row tint is visibly brighter) and glyph edges. Cause: rune-ref
  only models *linear* blending into an sRGB target. The `--snap`/window path uses
  `App::srgb_blend` (on by default; it premultiplies in sRGB encoding and blends
  gamma-space). The headless `Runtime` defaults to linear. Turning `set_srgb_blend(true)`
  on before replaying makes 100% of pixels differ, because rune-ref has no gamma-blend
  mode.

**Verdict:** rune-ref can produce PNG goldens, but only for a *linear-blend* rendering
of the app, which is not what users see on screen. Replacing Lavapipe needs:

1. Upstream: a gamma-space (`srgb_blend`) mode in rune-ref. Or accept linear-blend
   goldens as the canonical config, which means a spec decision and re-blessing
   `fixtures/ui/golden/png`.
2. Replay of every glyph atlas page and the image atlas. The probe copies page 0
   only and reports `off_page_glyphs`/`images`; rune-ref's `Scene` has a single atlas.
   It also needs a hard fail on kinds that `validate()` rejects (layers, blur, surfaces).
3. A `--snap-ref` path, or a test-side writer like `CV_REF_OUT`, so that
   `scripts/check-ui-png.sh` produces PNGs without Vulkan. The `png-diff` gate
   stays the same.
4. Budget for ≈1 min CPU per scene set at 2×. Alternatively, rune's own
   `render::cpu_boot` (multi-threaded, has `srgb_blend`) may be the better CPU
   candidate. It is not probed here.

Until then Lavapipe stays canonical.

## Consumption details worth keeping

- `Env { system_dark, scale }` — per-runtime; theme via `tok::theme(dark)`.
- `virtual_rows` keys items by `key_fn(&S, usize) -> Cow<str>`; handlers must
  resolve items by key/id, never captured index (upstream warns `memo` can
  preserve stale handlers).
- Headless run prints perf line (gpu init, frame cpu p50/p95) — usable as a
  free smoke-benchmark gate.
- `Runtime::with_text` accepts a `TextSystem` — font-injection seam for
  deterministic goldens.

## 2026-11-23 update — engine pin moved to boris 0.9.0

Mission gameplan ratified: boris **0.9.0** (vcs `66efcfb`, tag `v0.9.0`,
built w/ zig 0.17.1 — min is 0.17.0) because 0.8.2 lacks native Windows
support. Fixtures re-captured: same exit matrix, watch hello now
`"compiler":"boris/0.9.0"`. oliver 1.3.0 verified installed. Rust floor
1.99.1; Lavapipe = canonical PNG rasterizer; signature-graph (nostr/
atproto signing surface) approved — secrets stdin-only per spec.

## 2026-12-04 update — Boris pin moved to calver 2026.12.0

Capture Vector pins **2026.12.0** (vcs `ebe3ddc`, tag `v2026.12.0`, built
with zig 0.17.x). The product-version policy is unchanged: the exact pin is
provenance/recency evidence, while schema-bearing Boris contracts remain the
compatibility surface. Base IR remains `0.2.0`; the upstream release adds
read-only `boris scan`, changes init's success guidance to runnable
profile-driven commands, and advances Boris's embedded Oliver for a Cooklang
braced-name parse fix. Fixtures were regenerated from the real pinned engine:
capture, IR, editor, research, migration-lab, CLI-contract,
authority-oracle, and UI tree/layout scene goldens. The content-audit tool's independent
`boris_grammar_pin` remains `v2026.11.0`; frontmatter and identity grammar
did not change in this Boris release.

## 2026-12-03 update — Boris pin moved to calver 2026.11.0

Mission decision ratified: Boris now uses `year.month.release`; Capture Vector
pins **2026.11.0** (vcs `f35954e`, tag `v2026.11.0`, built with zig 0.17.x).
The pin is single-sourced in `cv-core::engine::BORIS_PIN`; product version is
provenance/recency evidence, while Boris contracts remain the compatibility
surface. Fixtures were regenerated from the real pinned engine: capture,
IR, editor, research, migration-lab, CLI-contract, authority-oracle, and UI
scene goldens. `boris init --help` now lists six starter archetypes (docs,
garden, cookbook, blog, textile, photo-gallery). The black-box authority
oracle records that standalone RSS emission no longer uses sibling transient
paths; its `rss` output kind has an empty transient suffix set.

## 2026-11-27 — Linux run-through of merged PR #210

Environment: Ubuntu 22.04.5 x86_64 cloud VM, KDE on X11 through TigerVNC,
llvmpipe CPU Vulkan, no hardware GPU; rustc/cargo 1.99.1; zig 0.17.0 for
the pinned engines. Tested revision: `main` at
`f06a4ac25b653b9e67bbee74fab812ee86d03a4f` (the PR #210 merge). This is
real Linux evidence, but it is still one narrow environment rather than a
Wayland/hardware-GPU/distribution/physical-machine matrix.

Passed locally:

- `cargo build --workspace` with the vendored rune pin.
- `cargo test --workspace --locked` on the real desktop session. The two
  windowed `ime_probe_scratch` snapshot tests accounted for 873 seconds on
  llvmpipe; the workspace run passed.
- `./scripts/check-ui-png.sh`; every captured scene diff was below the
  canonical Lavapipe tolerance.
- Ignored live engine tests with real pinned binaries:
  `live_smoke` 1/1 using locally built `boris/0.9.0` (vcs `66efcfb5`),
  and `lab_live` 4/4 using locally built `boris-migration-lab/0.8.1`.
  The lab emit-output matrix was accepted or honestly refused by pinned
  Boris exactly as the test expects.
- A scripted native Linux GUI migration-adoption pass was operator-reported
  using only the real pinned tools. The report says the lab generated a
  finished Hugo emit run; the actual `cv-app` window adopted it into an
  existing workspace below `content/pinned/site`; the UI reported
  `validate ok, build ok`; the real Boris build populated `dist/`; 12/12
  adopted Markdown files were byte-identical to the generated candidate
  files; adoption metadata, receipts, and provenance stayed under
  `.cv/imports/1795789013209-hugo/`; and no provenance-like keys were
  written into adopted Markdown frontmatter.
- The same operator report says all four currently open adoption UX issues
  reproduced in Linux GUI use: #216 (selection does not enable adoption
  until **Reload import runs**), #217 (subfolder placeholder is not an
  actual default), #218 (long inspector values clip), and #219 (completion
  feedback emphasizes the validate/build/watch gate more than what was
  adopted and where).

Limits of this evidence: no Wayland session, hardware GPU, distribution
matrix, native portal chooser, physical machine, screen reader, or full
Linux desktop CI runner was exercised. At the time of that migration pass
the complete issue #90 interaction capture matrix was not finished, so it
was not claimed there; #90 has since closed and is summarized in the
2026-11-30 entry below. The terminal commands above are reproducible, but
the native GUI adoption pass is only operator-reported: PR #223 preserves a
final-state screenshot, not the drive script, transcript, hash list, or artifact bundle. Treat the GUI
pass's byte-identity, frontmatter-cleanliness, exact-drive-path, and
#216/#217 details as requiring artifact-backed reproduction before they
are independent repository evidence.

## 2026-11-29 — issue #292 macOS Japanese input replay probe

Run on macOS 27.3 arm64, rustc 1.99.1, with real winit windows. Probe:
`python3 spike/macos-probe/japanese_replay.py --iterations 20 --native-iterations 3`.
Artifacts: `target/macos-probe/japanese-replay-nonzpcdn`; committed transcript:
`spike/macos-probe/japanese-replay-transcript.log`.

The vendored Rune checkout was aligned with `scripts/fetch-rune.sh` at the
pinned `2a59b0f95b82972478a497c42151dbcb3ca5c69f` rev, and `cargo build -p
cv-app --locked` completed before the probe run.

### Synthetic `--window-script` conversion replay — repeatable, but not Kotoeri

The synthetic lane passed **20/20** fresh-corpus runs. Each run tapped
`editor-body`, moved to the document end, supplied preedit `きょう`, supplied
conversion-shaped preedit `今日`, committed `今日`, and saved with Cmd+S.
Every run attached to `editor-1-1`, reached `rune-script-done`, wrote exactly
one terminal `今日`, wrote no unconverted `きょう`, and emitted no
`rune-script-error`. Mark timing drift stayed between 0.000 and 0.003 seconds.
Every run had the expected two real windows in CGWindowList.

This is repeatable evidence for focus acquisition, Rune replay delivery, and
commit bytes. It also shows that the preedit text was not mistakenly committed.
It does **not** prove painted marked text or a Kotoeri end-to-end path:
`--window-script` starts inside Rune after the OS input-message path, and the
saved-byte oracle cannot see the marked-text display.

### Native Kotoeri replay — blocked before the first key

The native lane made **0 attempts**. `loginwindow` was frontmost (pid 53925)
and the same pid held secure input, so generated keys would have gone to the
lock screen rather than the probe window. `AXIsProcessTrusted` and
`CGPreflightScreenCaptureAccess` were both false. A direct osascript keystroke
preflight failed with error 1002, and a direct CGEvent `A` did not reach a
Cocoa control while `loginwindow` stayed frontmost. The probe therefore did
not type `k/y/o/u` into the lock screen.

Kotoeri focus acquisition, OS-produced preedit, conversion selection, commit,
and cancellation remain unproven on macOS. Candidate-window placement also
remains unproven: no native composition ran, no candidate window appeared,
and there are no screenshots or positions to compare. The probe now records
before/during/after CGWindowList position diffs when an unlocked, permitted
macOS session can run the native lane.

Harness evidence only: `CV_EDIT` plus `--project` did not open the editor
unless `CV_PROJECT` also named the same corpus. In this checkout the editor
open raced the asynchronous workspace open and fell back to the repository
working directory. The probe sets both variables and changes no product code.

## 2026-11-30 — issue #26 macOS Japanese input: event injection is permission-blocked; placement plumbing gated headlessly

Run on macOS 27.3 arm64, rustc 1.99.1 (pinned toolchain), rune `2a59b0f`,
screen unlocked with an active user session (T3 Code/Firefox/ChatGPT
frontmost at various times). Probe: `python3 spike/macos-probe/japanese_replay.py
--iterations 2 --native-iterations 1`. Artifacts:
`target/macos-probe/japanese-replay-8klbte4i` (local evidence, not goldens).

### Synthetic lane reconfirmed on this checkout

2/2 runs passed all byte and replay checks (exactly one terminal 今日, no
unconverted きょう, `rune-script-done`, no errors, mark drift ≤ 0.001 s).
This is a regression smoke of the PR #296 result, not new evidence; the lane
was run at reduced iterations because each launch takes the foreground on a
machine in active use.

### Synthetic key injection is permission-blocked even when unlocked

The 2026-11-29 blocker was the lock screen. With the screen unlocked the
native lane still cannot run, for a different reason:

- `AXIsProcessTrusted` is false for the probe process chain, and generated
  keyboard events never arrive. Manual matrix against a frontmost Cocoa
  `NSTextView` control whose caret never moved: six CGEvent source/tap
  combinations (`privateState`/`hidSystemState`/`combinedSessionState` at
  `cghidEventTap`/`cgSessionEventTap`/`cgAnnotatedSessionEventTap`),
  `CGEventPostToPid`, and nil-source posting. Real user keystrokes reached
  the same control within the same minutes, so the failure is specific to
  synthetic injection. osascript keystrokes were already documented failing
  with error 1002 in the 2026-11-29 transcript.
- The probe's native lane now runs a delivery preflight before touching any
  input source: it posts harmless arrow keys to the Cocoa control and reads
  the caret back. In this run the control did become frontmost, both arrows
  were posted while it was frontmost, and the caret never moved
  (`caret_delta=0`), so the lane stopped with the precise verdict instead of
  switching input sources. The input source was never changed.
- Activation is also unreliable in this environment: the control
  self-activated in only 2 of 3 bare launches, and
  `NSRunningApplication.activate` from the probe did not foreground it.
  This is macOS focus-stealing prevention — the same failure shape as the
  focus loss the 2026-11-23 probe saw. Key posting now stops mid-sequence if
  the target leaves the foreground, so a lost-focus run cannot type into an
  unrelated window.

Kotoeri-produced preedit, conversion selection, commit, and cancellation
therefore remain unproven on macOS. Reproducing them needs the probe run
from a process with accessibility access (System Settings → Privacy &
Security → Accessibility) on an idle desktop.

### Candidate-window placement: app-side plumbing now gated; OS half unproven

The element-tree JSON already exposes `imeArea` — "where the input method's
candidate window opens" — and winit's `firstRectForCharacterRange:` serves
that rect to the OS. The app-side half of placement is now gated headlessly
and cross-OS by `crates/cv-widgets/tests/editor.rs`
`ime_area_follows_the_caret_and_spans_the_conversion_clause`:

- a focused input publishes the area; an unfocused one does not;
- the area tracks the caret across real key input (caret moves must go
  through key events: direct `TextEdit::set_caret` state mutation does not
  invalidate the paint walk that publishes the area);
- during conversion (a non-collapsed preedit cursor, the shape of a target
  clause) the area spans the clause — measured 33 pt wide for a 3-character
  CJK clause vs the 2 pt caret stub — and opens at the composition caret;
- with a collapsed preedit cursor the area follows the caret to the end of
  the preedit; after commit it is a caret stub again.

What remains unproven is only the OS half: that Kotoeri's candidate window
actually appears at that rect in a cv-app window. That needs the native lane
above. The probe now also drives a candidate-window sequence (Space then
Down, which reliably opens the list) with window snapshots bracketing each
step, and records placement verdicts comparing any input-method window's
position to the target window, so an unblocked run produces a machine-readable
placement verdict instead of raw positions alone.

## 2026-11-30 — issue #90 cross-OS UI evidence matrix closed

Issue #90 is closed with macOS, Windows and Linux runs, but the durability of
the evidence differs sharply by platform. Treat the Linux archives as the only
public interact-tree artifact set; the macOS and Windows interact-tree archives
were never uploaded and are considered lost.

- macOS (Apple M4, dry run in the #90 body, `main` @ `6154d18`): 76 headless
  captures completed without failures in about 1 min 40 s, and real-window
  `--window-script` replay worked. The archives and interact trees were not
  attached, so the public evidence is the issue-body report rather than a
  reproducible artifact bundle.
- Windows (Windows Server 2022 in a cloud VM, Microsoft Basic Render
  Driver/WARP): 77/77 headless captures exited 0, all four interact scripts
  produced videos, native pointer replay was smooth, palette replay stuttered
  on WARP without blank frames, and a hands-on main-window/editor session
  completed. The Windows build was `1146170`, one commit over then-`main`
  `7c4ba8e`, carrying the #31 editor-crash workaround; headless evidence was
  unaffected by that diff. The archives were never attached and are lost, so
  no public Windows interact trees exist.
- Linux (Ubuntu 22.04, KDE/KWin X11 over VNC, llvmpipe CPU Vulkan): the public
  archives preserve 75/75 scene captures, 9/9 size captures, 28/28 interaction
  mark PNGs and tree JSONs (11 pointer, 7 keyboard, 6 palette, 4 audit), 4/4
  motion traces, and 4/4 interaction videos, plus the native/Rune-demo evidence
  from the earlier partial run. The final interaction evidence is at
  `d4c0ef8f5e856110ff1c561fc2892aefeeb6be5d`; restored scene/size/native/Rune
  evidence is from `74284113ea1993731d726d3e92441421f736b86b`. That mixed
  provenance is deliberate evidence reuse: the range contains no production
  `crates/*/src` or vendored-Rune changes, only migration-lab fixture/test/pin
  churn. It is not a clean single-commit full rerun.

What this proves: the headless scene/tree/interact runbook can complete on all
three desktop OS families, including software rasterizers; scripted input
reaches the shell; and Linux's public interact trees do carry numeric
`hover`/`press` fields on top-level `elements` at the hover/press marks. What
it does not prove: hardware-GPU behavior, Wayland, other distributions or
physical machines, and Windows/macOS interact-tree parity (their archives are
unpublished). llvmpipe is not hardware: every sampled Linux trace frame missed
16.7 ms, with median CPU frame times around 230–390 ms, so those traces are a
smoke-benchmark fact about that software rasterizer, not a performance verdict.
The #90 keyboard trees contain no positive focus-ring/`focusVisible` evidence;
that gap is closed since 2026-11-30 outside the #90 archives: the
`pages-f6-focus` golden (tree + canonical Lavapipe PNG) proves the painted
ring on the inspector relations disclosure, and the ui-explore keyboard pass
captures the same `f6-focus` mark on every platform run (#322). Cross-OS scripted hover/press evidence remains
incomplete only because the macOS/Windows archives are lost, not because the
Linux `--at mark` export is empty.

## 2026-12-06 — issue #420 Windows evidence collection lane

Issue #420 adds a reproducible Windows evidence collector and CI/manual
runbook, but this entry is **infrastructure state, not completed Windows
platform evidence**. Do not cite it as proof of Windows behavior until a
completed artifact from the exact commit is linked here and its limitations
are read.

The lane is [`docs/runbooks/windows-ui-evidence.md`](../docs/runbooks/windows-ui-evidence.md),
backed by `.github/workflows/windows-ui-evidence.yml` and
`scripts/windows-ui-evidence.py`. A successful run uploads a GitHub Actions
artifact named `windows-ui-evidence-<full-commit-sha>-run-<run-id>-attempt-<n>`
for 90 days. The durable index is the workflow's run history:
<https://github.com/drawmeanelephant/capture-vector/actions/workflows/windows-ui-evidence.yml>.
Each artifact contains a compressed payload, `summary.md`, and
`artifact-manifest.json`; the payload carries the command transcript
(operator-home absolute prefixes redacted as `~` in the public artifact),
runner/OS/session/video-controller facts, the Rune pin check, canonical
ui-explore captures, real-window replay logs/traces, window inventories,
Windows UIA trees where available, editor save facts, dirty-close facts, and
any ffmpeg `gdigrab` desktop video the session could record.

This closes the repeatability gap left by #90 without revising its evidence
status: the prior Windows Server 2022 WARP archives remain lost. It also does
not erase the input-tooling boundary. At pinned Rune
`2079bb52c669573d2c473dbc729fda336945481b`, `--window-script` runs in a real
window but is app-side scripted input, cannot combine with `--tree` or
`--video`, and cannot exercise the OS pointer-message path. The bundle
therefore pairs native real-window logs/traces/UIA evidence with separately
captured headless element trees and videos. Hardware GPUs, physical machines,
IME composition, interactive desktop variations, and broad Windows support
remain unproven unless a future artifact explicitly proves that narrower
claim.

## 2026-11-30 — issue #325 platform keycaps and the headless boundary

Issue #325 uses its documented-boundary acceptance option. Headless exports
pin macOS keycaps so shared goldens stay identical across OSes. The `⌘`
labels in Linux's #90 headless palette captures are expected and do not
describe a native Linux window. The
[golden keycap contract](../fixtures/ui/golden/README.md#platform-keycaps)
records the pinning entry points.

`cv-widgets` now checks actual shell and editor element trees in three
isolated integration-test processes. `keycaps` pins Linux,
`keycaps_windows` pins Windows, and `keycaps_native` leaves the pin unset
to check the build target's fallback. Each checks simple and shifted
palette chords, visible command-button keycaps and their tooltips, and
editor command tooltips. The unpinned suite bypasses golden helpers so
their macOS pin cannot mask native platform selection.

Local verification on macOS arm64 with Rust 1.99.1 passed all nine
keycap checks with
`cargo test -p cv-widgets --test keycaps --test keycaps_windows --test keycaps_native --locked`.
Targeted clippy, formatting, and repository hygiene checks also passed.
The pinned workspace run was not green: an existing graph-scale timing
assertion failed once and passed on rerun, then the rerun stalled in
`stub_equals_process_on_every_corpus` with an orphaned fake-engine
`sleep 300`. That stalled test was stopped. These checks do not establish
a full pinned-toolchain workspace pass.

This establishes the rendering contract without a live Linux or Windows
capture. Native window painting and OS keyboard-event delivery remain
outside this evidence. The existing three-OS workspace CI job runs all
three suites; a local pin of Windows formatting is not a Windows run.
