# User guide

Capture Vector is a pre-release native desktop workbench for Boris
content. It is local-first: workspaces are ordinary directories, Boris is
the compiler, and Capture Vector is the operator interface over the graph,
diagnostics, research, audit, and publishing evidence.

This guide describes what the current build does. Aspirational product
behavior belongs in `spec/`, not here.

## Install and launch

There is no signed installer yet. Run from a source checkout:

```sh
./scripts/fetch-rune.sh
cargo build --workspace
cargo run -p cv-app -- --project /path/to/workspace
```

For a safe first run, use the demo workspace:

```sh
./scripts/demo.sh
```

The demo copies `fixtures/corpus-src/happy` to a temporary directory, so
edits do not touch the repository fixture. For a guided pass over a real
production-scale corpus, use the filed.fyi scale tour:
[`filed-tour.md`](filed-tour.md).

A full release layout can be built locally after fetching the pinned
engine; see `docs/PACKAGING.md`. Release packaging embeds Boris 2026.12.0 and
does not use whatever `boris` happens to be on `PATH`.

## Workspaces and the engine

A workspace is a Boris project directory. Launch resolution is:

1. `--project <dir>`
2. `CV_PROJECT=<dir>`
3. the most recent workspace
4. the fixture demo fallback

Press `mod+shift+O` to open a different folder. On macOS `mod` is Command;
on Windows/Linux it is the platform primary modifier.

Capture Vector can browse a workspace without Boris. The status line then
discloses `engine absent`; builds, watch rebuilds, and publish operations
need the pinned engine. Discovery order is `CV_BORIS_BIN`, bundled engine,
`PATH`, then an explicitly opted-in sibling checkout. Version mismatch is
a hard disclosure, not a warning to patch around.

## Migration imports and adoption

The Migrate module reads import runs from `.cv/imports/` and can start new
runs when the pinned `boris-migration-lab` is installed. Inventory-only
runs are evidence, not adoptable content. A successfully finished emit run
can be adopted when its mode exactly matches one of the registered emit
contracts: `hugo`, `jekyll`, `ghost`, `mkdocs`, `mastodon`, `instagram`,
`notion`, `substack`, `enex`, `obsidian`, or `wordpress`; a finished
`asset-filename` utility run is also adoptable. Other successful emit modes
remain evidence but are not adoptable because Capture Vector has not
registered their report contracts for adoption. Adoption then has two forms:

- **New workspace** — create a workspace from the candidate tree;
- **Existing workspace** — for importer modes, copy the candidate tree
  into a new subfolder rooted at the workspace's configured Boris input.
  `boris.json`'s `input` wins; otherwise `content` is the fallback only
  when it exists. A root input (`.`) is refused rather than copying into
  the whole workspace. For `asset-filename`, the choice is instead an
  in-place transformation of the same workspace the utility inspected: a
  captured content-input inventory proves the tree has not changed since
  the lab ran, accepted asset renames move through transaction-scoped hard
  links on the same volume (never a copy fallback, and refused where the
  filesystem cannot link or report file identity), and each Markdown page
  is replaced with the lab's post-image bytes after a best-effort compare
  against its journaled pre-image — portable atomic compare-and-replace
  does not exist, so that compare narrows the race but cannot close it.
  Rejected or colliding assets, and every page or asset transitively bound
  to a collision, stay untouched and are recorded.

Adoption keeps provenance under `.cv/imports/<run-id>/`; it never writes
Capture Vector provenance into Boris frontmatter. Existing-workspace
importer adoption preflights path and page-id collisions before writing
and refuses the whole merge rather than overwriting. In-place
asset-filename adoption invents no page ids and copies no pages into the
workspace; it rewrites existing Markdown references in place, so it cannot
duplicate an explicit Boris id. Its snapshot journal — bound to the run's
input inventory, the evidence digests, and the workspace instance — makes an
interrupted attempt converge phase by phase on retry, while any foreign
addition or edit after the journal refuses recovery instead of being folded
in; a staged temporary file whose identity was never journaled is left in
place as ambiguous foreign data for manual review. Both forms are watch-safe
and end
in the pinned engine's validate/build gate under the normal engine-seat
contract.

One current rough edge is visible in the UI rather than hidden: long
inspector values can clip without a discoverable full-value view (issue
#218).

## The shell

The shell follows an Outlook-style arrangement:

- module rail on the left;
- mailbox/navigation column;
- item list;
- reading pane;
- inspector on the right.

Current modules include Pages, Outputs, Audit, Research, and Activity.
The fixture demo (no workspace open, running from a checkout) adds a Demo
module whose `Simulate: …` palette verbs fake degraded states for the
headless verification harness. Real workspaces do not show it; set
`CV_DEBUG=1` to keep it there for debugging. Pages and outputs
come from the Boris project snapshot. Research and audit state live in the
workspace's `.cv/` sidecar, never in Boris frontmatter.

Keyboard basics:

| Key | Action |
|---|---|
| `mod+K` | command palette |
| `mod+1` … `mod+9` | switch module |
| `Tab` / `shift+Tab` | cycle mailboxes while no control is focused |
| `F6` | move keyboard focus into the inspector |
| `Up`/`Down` or `k`/`j` | move in the list |
| `Enter` | open the selected noun in a companion window |
| `mod+O` | follow the selected linked noun |
| `mod+shift+O` | open workspace |
| `mod+I` | toggle inspector |
| `Esc` | clear selection / close palette |

Palette rollover typing: when `mod+K` opens the palette, keeping `mod`
held and pressing printable keys in that same uninterrupted hold enters
those keys as the start of the query. Lifting `mod` ends rollover. A
chord pressed after `mod` is released and pressed again is a deliberate
command chord, not query text; while the modal palette is open it is
suppressed rather than executed, except `mod+K`, which still closes the
palette. Chords carrying Shift, Alt, or the non-primary command key are
never rollover text. There is one physical-input boundary: if `mod` has
never lifted, a deliberate `mod+I` is indistinguishable from typing `i`
during rollover, so the continuous typing interpretation wins. Release
`mod` before using a deliberate command chord.

Inspector chevrons are keyboard controls. Press `F6` to focus the first
one, `Tab` / `shift+Tab` to move through the inspector's disclosures and
other controls, and `Space` or `Enter` to open or close the focused one.
Expanding a long value or diagnostic location shows its complete text in
place, including every line of a multi-line value; collapsing it returns
to the first-line preview. While such a control is focused, `Tab` belongs
to control navigation rather than mailbox cycling. Moving the list
selection with `Up`/`Down` or `k`/`j` returns focus to the shell, where
`Tab` cycles mailboxes again.

While a dialog is open (a confirmation, the capture prompt, the filter
form, the recent-workspace chooser), it takes every key; the list behind
it does not move. Only one dialog shows at a time; the next one opens
when it closes.

| Key | Action in a dialog |
|---|---|
| `Enter` | run the highlighted button (Capture, Archive, Open, …) |
| `Esc` | cancel; clicking outside or the close button does the same |
| `Tab` / `shift+Tab` | next / previous field in a form |
| `Space` or `Down` / `Up` | next / previous option of a choice field |
| `Space` | flip a switch field |
| `Up`/`Down` | move in a chooser's list; typing filters it |

A secret dialog (an app password, a signing key) shows only dots. What
you type goes only to the app's secret store; it is never written to the
workspace, the log, or the element tree.

The command palette is the reliable inventory of module-specific verbs.
If a mouse action and the palette disagree, the palette/command behavior
is the contract to test against.

## Editing

Open a page in a companion window with `Enter`. Editing is plain source
editing, not WYSIWYG HTML editing.

- `mod+S` saves inside the workspace.
- `mod+Z` / `shift+mod+Z` (or `mod+Y`) undo/redo.
- `Tab` accepts the first visible completion when completions are open.
- Closing a dirty companion asks before discarding.

The save path is contained to the workspace. If the file changed on disk
after the buffer loaded, Capture Vector reports a fingerprint conflict
instead of silently overwriting it.

## Research, audit, and evidence

### Research notes and Oliver recovery

Research captures plain notes under `.cv/research/`. A successful capture
selects the new Inbox row immediately, so the reading pane is never left
at “Nothing selected” after the toast.

Rendered note reading uses the pinned Oliver CLI (`oliver 1.3.0`). Boris
and Oliver semantics stay external to Capture Vector; when Oliver cannot
be located or fails its exact version gate, the note remains readable as
source and the warning says so. That state is recoverable rather than a
dead end:

1. Open the degraded note's inspector and use **Open Doctor: Oliver
   recovery** (or open Doctor › Research manually).
2. Doctor shows the pin, the first located binary or absence, the exact
   search order, and the recovery guidance.
3. In a source checkout, use **Copy Oliver recovery command** and run the
   copied command:

   ```sh
   cargo run -p xtask -- fetch-oliver
   ```

   That command fetches, builds, gates, and stages the pinned binary under
   `vendor/engines` for release packaging. It does not alter process
   discovery by itself. For a development launch, either put the staged
   binary on `PATH` or point the shell at it before launching:

   ```sh
   export CV_OLIVER_BIN="$PWD/vendor/engines/oliver"
   ```

   Then reopen the workspace. If `CV_OLIVER_BIN` already points at a
   missing or wrong binary, fix or unset it first: an explicit override
   never falls through to another Oliver.

A packaged release already embeds `engines/oliver`. There is no packaged
in-place repair command; reinstall the package if that file is absent.

## Content audit

`boris-content-audit` checks editorial coverage and poetry/source alignment.
Its findings are advisory: they appear in Audit and never block validation,
building, or publishing. Boris `validate`/`check` remains the publication
authority.

Capture Vector currently integrates the pinned implementation
`boris-content-audit/0.2.0` (upstream commit
`b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3`, Boris grammar pin
`v2026.11.0`, built with the Zig 0.17 series). macOS and Linux are the only
supported platforms for this integration. Windows is unsupported until a
native Windows pass produces evidence.

The pinned binary also contains upstream's generic source-audit mode. Capture
Vector exposes it as an advisory app workflow with a workspace-local,
byte-preserved rule pack and grouped Audit worklists. It never becomes a
publish gate: repository `blocking` intent remains upstream data, while Capture
Vector enforcement is `advisory_only`.

### Fresh workspace to first report

1. Build the pinned tool and make this shell use it:

   ```sh
   ./scripts/fetch-content-audit.sh
   export CV_CONTENT_AUDIT_BIN="$PWD/vendor/boris-content-audit/zig-out/bin/boris-content-audit"
   ```

   Building it does not put the binary on `PATH`; the exported override is
   the explicit discovery path for the app launched from the same shell.
2. Open a workspace whose Boris input is a named directory below the
   project root. For a disposable first run:

   ```sh
   CV_DEMO_DIR=/tmp/cv-audit-demo ./scripts/demo.sh
   ```

   The happy corpus uses `content` as its input. `CV_DEMO_DIR` keeps the
   copied workspace and its `.cv` evidence inspectable after the app exits.
3. Open the Audit lane, run **Set up content-audit policy…** from the
   palette, and create the empty starter or import an existing policy.
   Creation/import does not run anything. The empty starter is a valid
   zero-population policy, so its report cannot establish clean content.
4. Run **Run content audit** from the palette. Wait for the status
   operation to finish, then use **Open latest content-audit report** or
   inspect `.cv/content-audit/<run-id>/out/report.v2.json` in the workspace.

If any step is unavailable, the palette command carries the reason. Doctor
shows whether the cause is tool discovery, the pin gate, workspace shape,
policy state, or degraded evidence.

### Run a generic source audit

1. Run **Set up source-audit rule pack…** and create the starter or import an
   existing JSON rule pack. The canonical file is
   `.cv/content-audit-rule-pack.json`; creation/import is explicit, atomic,
   no-clobber, and byte-preserving. Capture Vector checks only transport
   (workspace confinement, regular file/no symlink, readability, and byte
   bound). It deliberately does not parse rule semantics; the pinned tool
   remains the only rule-pack validator.
2. Run **Run generic source audit**. Each attempt uses a fresh
   `.cv/content-audit/<run-id>/` directory and the typed adapter's exact
   `--mode=generic` argv. Cancellation uses the same process-tree boundary as
   poetry audits.
3. A later completed run in the same conservative audit series passes the
   previous intact `findings.v1.json` back to the pinned tool as
   `--previous-findings`; upstream, not Capture Vector, produces
   `baseline.v1.json` and its delta classes.
4. The Audit lane's **Content audit** section shows generic run state, latest
   artifact state, and worklists grouped by rule, pack, collection, logical
   population, participant, and delta class. These rows are advisory and do
   not block preflight or publish.

Doctor discloses the rule pack's transport identity, generic artifact health,
retention pressure, and upstream's measured generic-mode memory limitation.

### Set up the policy

1. Open the Audit lane.
2. Run **Set up content-audit policy…** from the command palette (`mod+K`).
3. Create the empty starter policy or import an existing JSON policy.

The canonical policy is `.cv/content-audit-policy.json`. It is app-owned
state local to this checkout because `.cv` is normally gitignored. Copy it
deliberately if it should be shared. Creation and import are explicit,
atomic, no-clobber operations; neither runs an audit. Import copies bytes
exactly because reports hash the exact policy bytes.

Capture Vector checks only that the policy is confined to the workspace,
present, a regular non-symlinked file, readable, and no larger than 1 MiB.
It never parses the policy's JSON schema. If the schema is malformed, the
pinned audit tool reports that as exit-4 evidence. An absent policy means
nothing is audited. The empty starter's empty eligibility and poetry
mappings are an intentional zero population, never a clean pass.

The report schema and policy vocabulary belong to the upstream pinned tool.
Use the pinned upstream documentation when interpreting rule semantics:
the [policy schema](https://github.com/drawmeanelephant/boris-content-audit/blob/b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3/README.md#policy-file),
[report contracts](https://github.com/drawmeanelephant/boris-content-audit/blob/b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3/README.md#reports),
[delta mode](https://github.com/drawmeanelephant/boris-content-audit/blob/b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3/README.md#delta-mode),
and [output-ownership rules](https://github.com/drawmeanelephant/boris-content-audit/blob/b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3/README.md#safety-and-output-ownership).
Capture Vector mirrors only the typed report contract needed for evidence
and does not copy upstream policy documentation into this repository.

### Run an audit

The audit binary is optional. Build the pinned copy with:

```sh
./scripts/fetch-content-audit.sh
```

That leaves it under `vendor/boris-content-audit/zig-out/bin/` and prints
the expected version. Discovery order is `CV_CONTENT_AUDIT_BIN` → bundled
binary → `PATH` → opt-in sibling checkout (`CV_CONTENT_AUDIT_SIBLING=1`).
An explicit missing override never falls through to another binary. A
version mismatch is disclosed rather than silently accepted because report
and build-info contracts are pinned.

From the Audit lane's **Content audit** mailbox or the palette:

- **Run content audit** audits the policy's whole eligible population.
- **Run content audit with collections…** runs one scoped audit using the
  comma-separated collection filter entered in the dialog.
- **Cancel content audit** asks the running worker to stop. Cancellation is
  recorded as interrupted/cancelled evidence; it is never rewritten as a
  finished report.
- **Open latest content-audit report** opens the newest intact
  `report.v2.json` when one exists. Degraded, missing, malformed, and
  interrupted evidence does not masquerade as a readable report.

Runs are serialized through `.cv/content-audit/` evidence and the workspace
mutation lock. A run while another audit or workspace mutation holds the
relevant lock is refused before spawn. Retrying always creates a fresh run
directory; output trees are never merged.

### Live conformance verification

The default test suite uses checked-in captures and never requires a network
or a local audit binary. On macOS or Linux, the ignored live conformance test
runs the real pinned binaries through the production discovery path,
including a rerun delta and the Boris `validate`/`check` authority boundary:

```sh
CV_CONTENT_AUDIT_BIN="$PWD/vendor/boris-content-audit/zig-out/bin/boris-content-audit" \
CV_BORIS_BIN="$PWD/vendor/boris/zig-out/bin/boris" \
cargo test -p cv-app --test content_audit_e2e live_pinned -- --ignored --nocapture
```

Both environment variables are required for that test. They are not required
for ordinary development or CI fixture tests.

### Workspace-shape limits

The audit needs a named content root below the workspace root. Root-input
workspaces (the whole project directory as Boris input) are unsupported and
are refused before the tool starts. This avoids auditing `.cv`, build
artifacts, and other non-content files as if they were content.

The page family comes from `boris.json`'s publication `input_format`. An
absent `boris.json` uses the Markdown family. Markdown, Textile, and
Cooklang are explicit one-family runs. A Markdown audit never treats
Textile or Cooklang files as empty Markdown populations; a Textile or
Cooklang workspace audits that one family. Unknown input formats are
refused as not truthfully auditable.

### Read findings and reports

A completed schema-v2 report is projected into the existing Audit findings
mailboxes. Rows expose severity, rule, subject, source path, evidence class,
and lifecycle state; they never change publish authority. A missing report
or zero-population result is not evidence of clean content.

The **Content audit** mailbox summarizes the run control and newest known
evidence: terminal state, report state, page family, collection filter,
policy digest, record/exception counts, malformed-record count,
missing-coverage count, delta basis, report path, stderr path, and evidence
directory. A report older than the newest intact report in the same series
is superseded evidence, not the current answer. Corrupt or foreign bytes
remain on disk as degraded evidence; Capture Vector does not rewrite them
into a clean state.

The raw completion report is `.cv/content-audit/<run-id>/out/report.v2.json`.
Tool-owned output lives under `out/`; Capture Vector's `run.json`, `run.lock`,
and `stderr.log` sit beside it rather than inside the tool-owned output tree.
Schema-v2 is the typed evidence surface. Schema-v1 `report.json` is retained
only as byte-preserving input for a later delta comparison; product behavior
must not build on its legacy encoding.

### Delta and lifecycle semantics

Delta comparison is automatic when the newest intact completed prior report
belongs to the same audit series. A series is scoped by audit mode, page
family, source/content root identity, exact policy digest, exact collection
filter, and report format. Editing the policy bytes or changing the
collection filter starts a different series, so an unrelated prior report is
never used as a false baseline.

Findings use the same Audit lifecycle as other advisory findings: open,
ignored/snoozed, won't-fix, and fixed on a newer merge. Lifecycle state is
local evidence under `.cv/audit/`, separate from `.cv/content-audit/` run
evidence. It does not alter the upstream report or publication authority.

### Doctor and troubleshooting

Doctor includes content-audit tool health, discovery paths, version and
build-info against the pin, platform compatibility, evidence-run counts,
latest evidence state, and retention pressure. Use **Copy Doctor support
bundle** before reporting a tool-discovery or evidence problem; review the
bundle first because paths can be sensitive.


Research notes live under `.cv/research/`; JSONL records are the source
of truth and the SQLite index is rebuildable. Audit lifecycle state lives
under `.cv/audit/`. These namespaces carry independent schema stamps, so
one sidecar namespace can migrate without rewriting the others.

Boris output and diagnostics are evidence. Do not treat a disclosed
degraded state as a crash:

- `engine absent` means no pinned engine was found;
- `version mismatch` means the first discovered engine was the wrong one;
- `watch dead` means the watch subprocess ended and the UI is disclosing
  that fact.

The Doctor shows the facts behind each one. Click the engine chip in the
status bar, or run **Open Doctor** from the palette. Its sections cover
the engine (binary, how it was found, version and build info against the
pin, the search order), the migration lab, content-audit tool, and
Research's Oliver renderer (the same locate, version/pin and search-order
facts; content audit also includes evidence health), the capability probe,
the watch session, the `.cv/` store's schema stamps, locks and
`.cv/imports/` evidence health, and this app build.

The runbook has the diagnostic flow for each: `docs/runbooks/desktop-app.md`.

## Logging and support bundles

Structured logs are JSONL:

```sh
CV_LOG=debug CV_LOG_FILE=/tmp/cv.log cargo run -p cv-app -- --project /path/to/workspace
```

Keys that look secret (`token`, `password`, `secret`, `nsec`, and similar)
are dropped by the logger, but page bodies and local paths can still be
sensitive. Read logs before attaching them to an issue.

**Copy Doctor support bundle** (palette) copies a JSON report of the
Doctor's sections. It leaves out page bodies, the engine, migration lab,
content-audit and Oliver absolute paths, environment values, and
secret-looking fields, and replaces the workspace root and home directory
with `<workspace>` and `~`. Read it before attaching it to an issue.

For UI problems, include the headless element tree:

```sh
cargo run -p cv-app -- --scene canary --tree target/qa.tree.json
```

Element-tree JSON is the cross-platform evidence format. PNG goldens are
only canonical on the Linux Lavapipe configuration.

For a full per-platform UI evidence bundle — every scene capture, scripted
hover/press/focus interactions, motion traces, and window-size passes —
the canonical runbook is `scripts/ui-explore.sh`: run
`bash scripts/ui-explore.sh` from the repo root, then
`bash scripts/ui-explore.sh pack`, and attach the archives it prints to
the platform-evidence issue. Its header comment documents the phases, the
audit row-key derivation, and the `CV_AUDIT_ROW_KEY` debugging override.

## Platform status

- macOS is the primary development platform.
- Linux has X11 evidence spanning real windows, multi-window behavior,
  ibus/anthy IME, headless scene captures, and an operator-reported
  scripted native migration-adoption pass whose detailed file/provenance
  claims still need artifact-backed reproduction. Treat Linux as
  evidence-backed but still narrow:
  CI has no Linux desktop runner, and Wayland, hardware GPUs, distribution
  differences, native portal dialogs, and physical-machine behavior are not
  a support matrix. A bundled fallback covers common Japanese, Chinese and Korean
  text, but not U+9FA6..U+9FFF, nearly all CJK Extension A, any Extension
  B, some kana, or regional `locl` glyph variants.
- Windows is explicitly unproven unless a linked issue/test says
  otherwise. `docs/runbooks/windows-ui-evidence.md` describes the
  artifact-producing evidence lane; the existence of that lane, or of a
  narrow WARP artifact, does not itself change this platform status.

Do not infer support from "it compiles." `spike/FINDINGS.md` is the
capability evidence ledger.

## Troubleshooting

Open the Doctor first (the engine chip, or **Open Doctor** in the
palette), then `docs/runbooks/desktop-app.md`. The short version:

```sh
rustc --version
git status --short
./scripts/fetch-rune.sh
cargo test --workspace --locked
```

Then file the bug template with the exact command, revision, platform,
structured logs, and tree JSON for UI behavior.
