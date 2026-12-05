# Runbook — Capture Vector desktop app

Capture Vector is a local desktop app. There is no server, no on-call
rotation, and no remote deploy. This runbook covers the failure modes an
agent or maintainer can hit on a workstation.

## First checks

Open the Doctor first: click the engine chip at the left of the status
bar, or run **Open Doctor** (`shell.doctor`) from the command palette
(`mod+K`). It answers most of the questions below without a terminal:

- **Engine**: which Boris binary this window runs, how it was found
  (`CV_BORIS_BIN`, bundled, `PATH`, sibling checkout), its `--version`
  and `--build-info` against the pin, and every path the search tried.
- **Migration lab and content audit**: the same locate, version/pin and
  search-order facts for `boris-migration-lab` and `boris-content-audit`,
  plus content-audit evidence health and retention pressure.
- **Capabilities**: what the probe saw on this OS (watch, serve,
  validate, content writes) and whether the watch is native or one-shot.
- **Watch session**: live or dead, the last cursor and exit, and the last
  non-recoverable failure with its diagnostics.
- **.cv/ store**: each namespace's schema stamp against what this build
  reads, who holds the writer locks, where the rebuildable research
  index lives, and whether `.cv/imports/` run records and review log are
  healthy or degraded.
- **App build**: version, commit, target, toolchain, and logging state.

**Copy Doctor support bundle** (palette) puts a JSON report of every
section on the clipboard for an issue. It leaves out page bodies, the
engine and migration lab's absolute paths, environment values, and
secret-looking fields; the workspace root and home directory become
`<workspace>` and `~`.

If the app does not start at all, or you need a clean baseline:

```sh
rustc --version                 # expect 1.99.1
git status --short              # do not debug on top of unknown edits
./scripts/fetch-rune.sh         # vendor/rune present?
cargo test --workspace --locked # fixture-only gate
```

If the app starts but the workspace is wrong, check the launch order:
`--project` → `CV_PROJECT` → most recent workspace. `mod+shift+O` opens
the folder picker; the recent list lives under the platform config dir
(`CV_CONFIG_DIR` overrides it).

## Symptom: app exits immediately

1. Run it in a terminal, not from a bundle:
   `CV_LOG=debug ./scripts/dev.sh --project <dir>`.
2. `vendor/rune` missing or at the wrong rev: rerun
   `./scripts/fetch-rune.sh`; it prints the expected
   `[patch.crates-io]` block.
3. GPU/windowing failure: try the headless gate
   `cargo run -p cv-app -- --scene canary --tree target/canary.tree.json`.
   If that passes, the failure is in native window creation, not the app
   model.
4. Linux: install `libvulkan-dev`, `mesa-vulkan-drivers`,
   `libxkbcommon-dev`.

## Symptom: "engine absent" / "version mismatch"

- Doctor → Engine names the refused binary (or lists every searched path
  when none was found) and what the pin wants.
- The app browses the workspace without Boris; publishing and rebuilds
  need it.
- Put a real `boris/2026.12.0` (vcs `ebe3ddc`) on `PATH`, or set
  `CV_BORIS_BIN=/path/to/boris`.
- Version mismatch is deliberate: the contract mirrors are keyed to the
  pinned engine. Do not "fix" it by editing the version string; build the
  pinned tag (`v2026.12.0`) or point `CV_BORIS_BIN` at it.
- A sibling checkout is only considered with `CV_BORIS_SIBLING=1`.

## Symptom: content audit unavailable or evidence degraded

Doctor → Content audit is the first authority for tool discovery. Check
whether the state is absent, override-missing, version mismatch, gate
failure, unsupported platform, or located. The pinned tool is
`boris-content-audit/0.2.0` at commit
`e19720429e13f799434d13c6b03f1047d8db3438`; macOS and Linux are the only
supported platforms.

- Build it with `./scripts/fetch-content-audit.sh`, put it on `PATH`, or
  set `CV_CONTENT_AUDIT_BIN` to the executable. An explicit override that
  is missing or not executable never falls through to another binary.
- Sibling-checkout discovery is opt-in only (`CV_CONTENT_AUDIT_SIBLING=1`).
- A version/build-info mismatch means the binary is not the pinned contract;
  do not patch version strings. Build or point at the pinned tool.
- Root-input workspaces are unsupported. Use a workspace with a named
  content root below the project root.
- `.cv/content-audit-policy.json` must exist before a run. Capture Vector
  refuses symlinked, non-regular, unreadable, or over-1-MiB policy files
  before spawn. Malformed JSON/schema is different: it is upstream exit-4
  evidence, not a local file-boundary refusal.
- If the tool reports an output-ownership error, inspect
  `.cv/content-audit/<run-id>/out/`. Capture Vector creates a fresh output
  tree per run and must not write into foreign or pre-existing tool output.
  Preserve the tree as evidence rather than hand-editing it.
- A missing `report.v2.json`, decode failure, interrupted lockless run, or
  oversized/corrupt artifact is degraded evidence. It is not zero findings
  and not a clean pass. Doctor shows the latest evidence state and scan
  degradation without rewriting the bytes.

## Symptom: migration lab absent / version mismatch

`boris-migration-lab` powers the Migrate utility. It is optional: without
it everything else works, and the app discloses the absence.

- Doctor → Migration lab names the refused binary (or lists every
  searched path when none was found) and what the pin wants.
- Build the pinned lab (commit and tool id are in `fixtures/MANIFEST.toml`
  under `[migration_lab]`; needs git, a Zig compiler in the 0.17.x series,
  and network): `./scripts/fetch-migration-lab.sh`. It builds into
  `vendor/boris-migration-lab/zig-out/bin/` and prints the
  `CV_MIGRATION_LAB_BIN` line to export. `zig_series` is the Zig compiler
  series requirement; `zig_version` is the Zig compiler version recorded
  in the original tool pin. For schema-1 pins that omit `zig_series`,
  readers derive it from `zig_version`; a present value must match that
  series. Capture metadata does not record the Zig compiler, so
  `zig_version` is pin provenance, not capture evidence or an exact-patch
  requirement. The pinned lab's upstream minimum is Zig 0.17.0; Capture
  Vector accepts release versions in the proven 0.17.x series and refuses
  prerelease, build-metadata, malformed, or other-series versions.
- On Windows, run the fetch from an MSYS2/Git Bash shell through explicit
  Bash. This is the invocation with Windows runtime evidence:

  ```sh
  env ZIG=/c/tools/zig-x86_64-windows-0.17.0/zig.exe /usr/bin/bash ./scripts/fetch-migration-lab.sh
  ```

  Direct `ZIG=… ./scripts/fetch-migration-lab.sh` execution is not known
  to be equivalent on MSYS: the original Windows evidence reported that
  form still trying plain `zig`, and no newer MSYS runtime evidence is
  available.
  POSIX regression coverage exercises direct inline assignment only as
  POSIX behavior. A separate `ZIG=…` line is shell-local unless it is
  exported:

  ```sh
  export ZIG=/c/tools/zig-x86_64-windows-0.17.0/zig.exe
  /usr/bin/bash ./scripts/fetch-migration-lab.sh
  ```

  Native-drive spellings (`C:\…` or `C:/…`) are converted through
  `cygpath` when needed; quote backslash spellings and paths containing
  spaces so the shell passes each path through as one argument.
- Discovery order matches Boris: `CV_MIGRATION_LAB_BIN` → bundled
  `engines/` → `PATH` → `<workspace>/../boris-migration-lab/zig-out/bin`,
  the last only with `CV_MIGRATION_LAB_SIBLING=1`.
- The gate is `boris-migration-lab --version` printing the pinned tool id
  (`boris-migration-lab/0.8.1`). The binary cannot report its commit, so
  build from the pinned commit rather than trusting a renamed binary.
- `InputSymlink`/`OutputSymlink` means a chosen input or output spelling
  contains a symlink. `cv-engine` deliberately does not canonicalize that
  spelling away: it refuses the symlink before spawning, except for
  root-level OS aliases such as macOS `/tmp`, `/var` and `/etc`. Choose
  the real path instead; from a shell, pass `/private/tmp/...`.
- Live checks, including the pin-skew check of emitted pages against the
  pinned Boris:
  `CV_MIGRATION_LAB_BIN=… CV_BORIS_BIN=… cargo test -p cv-engine --test lab_live -- --ignored --nocapture`.

## Symptom: watch dead / rebuilds never land

1. Doctor → Watch session shows whether the session is live, the last
   exit, and the last non-recoverable failure with its diagnostics.
   Doctor → Engine confirms the version gate passed (`--version` and
   `--build-info` against the pin).
2. Reproduce with the captured sessions:
   `cargo test -p cv-engine --test watch_resync`.
3. Run the opt-in live smoke locally only if a pinned binary exists:
   `cargo test -p cv-engine --test live_smoke -- --ignored --nocapture`.
4. Capture structured logs with `CV_LOG=debug CV_LOG_FILE=/tmp/cv.log`
   and include them in the issue.

## Symptom: corrupt research store

- Doctor → .cv/ store shows each namespace's schema stamp, the writer
  locks, and the research index path.
- JSONL under `<workspace>/.cv/research/` is the source of truth; the
  SQLite index is rebuildable.
- Close the app, move the index aside (not the JSONL), and reopen. Use the
  exact research index path shown in Doctor. The index lives in OS app-data,
  not under `<workspace>/.cv/`. The app rebuilds it.
- If the JSONL itself is torn, restore from your backup or version
  control; do not hand-edit provenance records.

## Symptom: editor cannot save

- The save path is rooted at the workspace. A page outside the workspace
  is refused by design.
- Conflicts are reported when the on-disk fingerprint changed; reopen the
  page to reload the clean buffer, or keep the dirty buffer and copy the
  text out.
- Closing a dirty companion asks save/discard; a crash loses unsaved
  buffer text.

## Signature effects (opt-in)

The GPU effects (rail aurora in dark mode, a glow on Activity when a
build finishes, a breathing engine chip while a watch session is live)
are off by default and never run under reduced motion. To look at them:

```sh
cargo run -p cv-app --features effects -- --scene effects   # scripted
CV_EFFECTS=1 cargo run -p cv-app --features effects           # live app
```

Without `--features effects` the flag still adds the chip pulse and glow
gradient, but the rune-fx layers draw nothing. If an effect misbehaves on
a GPU, build without the feature or unset `CV_EFFECTS`; the plain shell
is unchanged.

## Rollback a bad build

This app is not deployed, so rollback is a local checkout operation:

```sh
git switch main
git revert <bad-commit>        # prefer a revert over rewriting history
./scripts/fetch-rune.sh
cargo test --workspace --locked
```

Fixtures are byte-pinned. If a fixture change is suspect, restore
`fixtures/` from the last known-good commit and rerun
`cargo test -p cv-fixtures`.

## Escalation

Open an issue with:

- the Doctor support bundle (palette: **Copy Doctor support bundle**);
- OS and version, `rustc --version`;
- the launch command (never include secrets);
- `CV_LOG=debug` JSONL;
- the headless `--tree` output if the UI is involved;
- whether the workspace opened from `--project`, `CV_PROJECT`, or recent.
