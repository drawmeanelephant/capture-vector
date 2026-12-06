# Architecture (v3 — normative)

Supersedes all prior architecture docs. The master prompt is
`PROMPT-v3.md`; this file is its structural companion. Decisions here
survived eight adversarial reviews — the rationale trail is in
`spec/synthesis/`.

## Stack

- Rust, edition 2024, cargo workspace. macOS / Windows / Linux.
- rune for all UI — **vendored, not a git dep.** Wave-0 probe proved a git
  dep cannot resolve: rune patches `parley_engine`/`winit`/`wgpu-hal`/
  `sctk-adwaita`/`accesskit_{windows,macos}` via local `vendor/` paths and a
  dependency's `[patch]` does not propagate to dependents. Rune lives at
  `vendor/rune` (submodule or `xtask`-managed checkout at a pinned `dev` rev
  recorded in `spec/UPGRADES.md`); dependents use `path` deps and replicate the
  six-entry `[patch.crates-io]` block in the workspace root `Cargo.toml`.
- rusqlite (bundled) for durable app state. redb rejected: predicates
  are the product (smart mailboxes, backlinks, triage) and FTS5 is free.
- Boris + Oliver as external binaries — subprocess, never linked in v1.
- No tokio requirement in contracts: ports are synchronous/channel-sink
  to match rune's `&mut State` + wake-drain model.

## Crate map — split by privilege and dependency, not by lane

```
cv-core       domain types + SYNC ports + event/state vocab. NO IO, NO async, NO UI.
cv-contracts  serde mirrors of Boris + migration-lab JSON, version-keyed. Fixture-decode tests only.
cv-fixtures   captured corpora + lab runs, StubEngine + StubStore + StubLab.
              Test fixtures for lanes. cv-app is the production exception for
              fixture-backed scenes; the Store implementation is cv_store::docs.
cv-engine     the ONLY Command owner: RawSubprocess + EngineScheduler.
cv-store      JSONL evidence trail + per-namespace migration tracks + app-data
              index paths. Owns confined-path and workspace-mutation
              primitives, the production Store implementation
              (`docs::DiskStore`) and its rebuildable rusqlite index.
              cv-ledger and cv-notes own their lane indexes.
cv-rules      SEO/AEO: pure fn(ArtifactSet, Ruleset) -> Report.
cv-ledger     evidence: artifacts→checks→claims→deliveries.
cv-publish    target registry + PreflightGrant + delivery adapters.
cv-notes      capture inbox, research silo, promote-to-page.
cv-model      AppState slices + AppEvent + cascade dispatcher + pure *Model
              builders per lane directory. NO rune, NO IO.
cv-widgets    the ONLY crate importing rune/rune-kit (version firewall).
cv-ui-editor  rich editor — peeled day 1 (ropey, highlight, IME).
cv-app        composition root + rune shell wiring. Integrator-owned.
xtask         fetch-engines, fixtures refresh, codegen, parity checks, release.
```

DAG: `cv-app` → `cv-model`/`cv-widgets`/lane services → `cv-engine`/
`cv-store` → `cv-core`/`cv-contracts`. `cv-core` and `cv-contracts`
depend on nothing in-workspace. The engine/store row has one ratified
refinement: `cv-engine` may depend on `cv-store` for confined paths and
workspace-mutation locks: the lock is `.cv` evidence state, and confined
resolution is the shared workspace write discipline owned by `cv-store`;
`cv-store` never depends on `cv-engine`. One `cv-ui` crate was explicitly
rejected — it creates a
`cv-app`↔`cv-ui` cycle, defeats `cargo-deny` (it can't see intra-crate
module boundaries), and forces every lane's tests to link the editor/GPU
stack.

<!-- crate-boundaries:begin -->
### Machine-checked dependency edges

`scripts/check-crate-boundaries.py` compares this table with `cargo
metadata --no-deps`; change the table, the checker, and the manifests
together. `cv-store` owns the confined-path and workspace-mutation
primitives: the mutation lock is `.cv` evidence state, and confined
resolution is the shared write discipline for workspace evidence and
content. `cv-engine` depending on `cv-store` for those primitives is
therefore a ratified edge; it does not weaken the rule that only
`cv-engine` spawns processes. Do not extract a shared filesystem crate
while consumers need only these workspace-confined content/evidence
operations; revisit if non-workspace filesystem consumers appear.

Production in-workspace edges (normal dependencies, optional included):

| Crate | Allowed in-workspace dependencies |
|---|---|
| `cv-core` | none |
| `cv-contracts` | none |
| `cv-fixtures` | `cv-contracts`, `cv-core` |
| `cv-engine` | `cv-contracts`, `cv-core`, `cv-store` |
| `cv-store` | `cv-core` |
| `cv-rules` | `cv-core` |
| `cv-ledger` | `cv-contracts`, `cv-core`, `cv-store` |
| `cv-publish` | `cv-contracts`, `cv-core`, `cv-ledger`, `cv-store` |
| `cv-notes` | `cv-contracts`, `cv-core`, `cv-store` |
| `cv-model` | `cv-contracts`, `cv-core`, `cv-notes`, `cv-rules` |
| `cv-widgets` | `cv-core`, `cv-model`, `cv-ui-editor` |
| `cv-ui-editor` | `cv-core`, `cv-store` |
| `cv-app` | `cv-contracts`, `cv-core`, `cv-engine`, `cv-fixtures`, `cv-ledger`, `cv-model`, `cv-notes`, `cv-publish`, `cv-rules`, `cv-store`, `cv-ui-editor`, `cv-widgets` |
| `xtask` | `cv-core`, `cv-engine` |

Development-only in-workspace edges (`dev-dependencies`; an edge already
allowed in production is not repeated, and rows not listed have none):

| Crate | Additional development dependencies |
|---|---|
| `cv-engine` | `cv-fixtures` |
| `cv-store` | `cv-fixtures` |
| `cv-ledger` | `cv-fixtures` |
| `cv-publish` | `cv-fixtures`, `cv-rules` |
| `cv-notes` | `cv-engine`, `cv-fixtures` |
| `cv-model` | `cv-fixtures` |
| `cv-widgets` | `cv-fixtures` |
| `cv-ui-editor` | `cv-fixtures` |

`cv-core` may use only `serde`, `serde_json`, and `thiserror` as external
production dependencies; `cv-contracts` may use only `serde` and
`serde_json`. Neither crate may use filesystem, process, thread, network,
UI, async, or platform-system APIs in `src/`; integration tests outside
`src/` may read captured fixtures. `rune` and `rune-kit` remain
`cv-widgets`-only, and no workspace crate may declare `tokio` or
`async-std`.
<!-- crate-boundaries:end -->

## Engine boundary — RawSubprocess only, capability-honest

`cv-engine` is the sole `std::process::Command` owner. `boris-editor`
(the upstream loopback host) was **evaluated and rejected for v1**:
watch/validate daemons unsupported on Windows, 100-event/4 MiB ring,
HTTP+token overhead, second conformance matrix — zero unique
capability. Its proven mechanisms are adopted into our contract
instead (fingerprinted saves, bounded ring + resumption cursor,
snapshot recovery). Re-evaluate if upstream gains Windows watch.

- `Engine` trait exposes **capability ports**: `watch`, `authoring`,
  `content_write`, `commands`. Platform gaps are honest, not hidden.
- Binary: `CV_BORIS_BIN` → bundled → PATH → sibling. `--version` gate +
  `--build-info` recorded. **Vendored from the same pinned commit as
  any future host — one pin in `MANIFEST.toml`. No BYO.**
- `EngineScheduler` per workspace: serialize mutating verbs,
  parallelize reads, one watch session; a running watch holds the
  `dist/` writer seat — mutating verbs stop-watch first or write to a
  separate output dir.
- Watch NDJSON rides **stderr**; `hello` + `watch_events_schema==1`
  handshake required or kill the child. Exit `0/1/2/3` →
  `Ok/ContentFailure/UsageError/IoFailure`.
- **CV-owned cursor** `(engine_session_id, seq)`; session change →
  `Engine::snapshot()` full resync. `broadcast` Lagged + malformed lines
  handled explicitly.
- Per-OS capability probe at startup; Windows fallback = one-shot
  builds + file watcher, decided by probe not assumption.
- Secrets: keychain → stdin at sign time only. Mock backend for CI.
- Custom Boris verbs fail closed when they would cross an authority
  boundary Capture Vector does not own. Standard.site custom access is
  limited to the offline artifact verbs `plan`, `records`, and `verify`;
  session-capable `login`, `sessions`, `logout`, `publish`, `smoke`,
  unknown future subcommands, and every `--session-root` spelling are
  refused before spawn rather than allowed to read or mutate Boris's
  default `$HOME` session store.
- Pre-spawn output authority is deliberately narrower than Boris's
  compiler grammar. Capture Vector must know only: workspace confinement
  and symlink/case aliases; `.cv` metadata versus owned output lanes; the
  effective content input; the write candidates named by captured CLI
  output spellings or a typed publication profile; and the sibling
  transient paths pinned Boris can create, replace, or delete. Those
  write-candidate and transient facts live in the generated, pin-keyed
  `fixtures/boris-authority-oracle.json`, refreshed with
  `scripts/capture-authority-oracle.py` whenever the Boris pin moves.
- Boris remains the authority for CLI legality and mode conflicts,
  target-target overlap, theme/layout/static input protection, artifact
  placement inside a target, execution support for profile fields, and
  all publication semantics. Capture Vector must not grow a parallel Rust
  implementation of those rules; unsupported or contradictory invocations
  reach Boris and fail there unless they independently cross Capture
  Vector's workspace authority boundary.

## State & identity

- `NounId = (AccountId, NounKind, StableId)`; `NounKind` branded newtype
  + `pub const` well-knowns + noun-view registry + mandatory fallback +
  a test asserting every produced kind has a view.
- `StableId` is **never a filesystem path** — renames/reparents must not
  break selection, backlinks, snoozes.
- `NounAttrRow` projection contract: lanes project nouns to uniform
  attribute rows; smart-mailbox conjunctions evaluate those, never a
  central `match`.
- `AppState` = per-lane slices in `cv-model`; `AppEvent` =
  **lane-namespaced** variants (`AppEvent::Audit(AuditEvent)`), payload
  enums in lane-owned files under `cv-core/src/events/`.
- Event envelope `{workspace, snapshot_epoch, build_id, cursor,
  event_id, payload}`; commit boundary = event + store mutation +
  derived-work outbox atomically; cursor advances after commit; derived
  work idempotent by `event_id + input_hash`.
- `Clock` + `IdGen` ports. Diagnostics carry build-version tags;
  stale-diagnostic policy is specified (dim or diff-remap).

## Store discipline

- `<project>/.cv/` — schema_version, single-instance lock, JSONL
  evidence trail (**source of truth**), notes silo pointer, prefs.
- `cv_store::docs::DiskStore` is the production `Store` implementation.
  `.cv/store/docs.jsonl` is the source of truth, and `index.sqlite` in the
  OS app-data directory is a rebuildable projection.
  `cv_fixtures::stub_store::StubStore` is the in-memory test oracle.
  Sessions that must not write a workspace journal use `EphemeralStore`.
- SQLite lives in **OS app-data keyed by project id** — a rebuildable
  index (`.cv` WAL files under iCloud/Dropbox sync corrupt; this removes
  the hazard and makes `store-corrupt` recovery = delete + rebuild).
- Never persist Boris IR into SQLite — `Arc<GraphDocument>` in memory.
- Per-namespace migration tracks `(namespace, version)` — no global
  migration-integer contention across lanes.
- Atomic `*.tmp`+rename saves (Boris watcher treats rename as one clean
  change); Windows rename-retry semantics specified (sharing violations
  under reader handles).
- Note→page provenance lives in the `.cv/` sidecar map — **never
  frontmatter** (closed key set, hard `EFRONTMATTER`, verified).

## Parallelism rules (the crown jewels)

1. Wave 0 = chassis: skeleton, contracts, real-captured fixtures for
   ALL corpora (hand-authored Boris fixtures are **banned**),
   `StubEngine`, empty shell on fixture mailbox, **rune capability
   probe**, **canary vertical slice** (event → cascade → store →
   redraw). Then all lanes fan out.
2. `cv-core` append-only after wave 0, with an explicit
   **contract-hardening checkpoint after the first vertical slice,
   before full fan-out**.
3. `fixtures/MANIFEST.toml` Engine-owned; lanes assert by name; fixture
   format carries `schema_version`; `xtask fixtures refresh`; live-smoke
   CI on every pin bump; `StubEngine ≡ ProcessEngine` conformance runs
   continuously.
4. Ownership by path; workspace `Cargo.toml` members wave-0/integrator-owned.
5. **Element-tree + layout-geometry JSON goldens gate on 3 OSes**; PNG
   goldens gate one canonical software-rasterizer config, advisory
   elsewhere. Bless mechanic + named visual reviewer.
6. Every lane's golden set includes degraded states (engine-absent,
   version-mismatch, dead-mid-watch, store-corrupt).
7. Scale envelope is written down: 5k pages, diagnostics rivers,
   rebuild bursts — virtualized lists, event coalescing, `Arc` shared
   graph, stable-ID finding dedup `(code, subject, target-hash)`.
