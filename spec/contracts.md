# Contracts (v3 — normative)

The shared vocabulary. Wave 0 turns this into compiling Rust across
`cv-core` + `cv-contracts`. All ports are **synchronous / channel-sink**
— `cv-core` has no async, matching rune's `&mut State` + wake-drain
model. Sources of truth for Boris payloads: `docs/contracts/` upstream,
never our imagination.

## Identity (`cv-core::id`)

```rust
pub struct NounId { pub account: AccountId, pub kind: NounKind,
                    pub stable: StableId }     // StableId NEVER a fs path
pub struct NounKind(String);                   // private field: mint only
                                               // via NounKind::register
pub mod noun_kind { pub const PAGE: &str = "page"; pub const FINDING: &str
    = "finding"; pub const PLAN: &str = "plan"; pub const RECEIPT: &str
    = "receipt"; pub const NOTE: &str = "note"; pub const OUTPUT: &str = "output";
    pub const ALL: &[&str] = &[ .. ]; }        // closed minting set
pub struct Selection { pub account: AccountId, pub mailbox: String,
                       pub noun: Option<NounId> }
```

Noun-view registry with a mandatory generic fallback; a test asserts
every produced kind has a registered view.

Page identity amendment: a durable page `StableId` is the page's explicit
Boris `id` frontmatter value. Boris's omitted-`id` fallback is computed
from the current content path, so before Capture Vector pins it that
string is only provisional identity, not a stable reference. On first
observation and on every disk-truth resync of a write-capable workspace,
Capture Vector writes the current fallback verbatim into `id:` through
the fingerprinted staged mutation port. That write is semantic-preserving
— Boris was already using the same entity id for wikilinks, parents, and
output routes — and it is journal-visible as a pages-lane event. Once
pinned, an external rename changes only the path; selection, research
backlinks, and finding snoozes continue to key off the unchanged
`StableId`. If pinning is impossible or is ambiguous because migration
provenance already names that fallback id, the fallback remains
provisional. It may keep disk content browsable, but no cross-rename
guarantee attaches to it, and provenance must never attach to such a
path squatter. Identity cannot be recovered retroactively for a rename
that happened before Capture Vector first observed and pinned the page.

## Events & dataflow (`cv-core::events`)

```rust
pub struct Envelope { pub workspace: WorkspaceId, pub epoch: SnapshotEpoch,
                      pub build: Option<BuildId>, pub cursor: Cursor,
                      pub event_id: EventId, pub payload: AppEvent }
pub enum AppEvent { Audit(AuditEvent), Engine(EngineEvent), Notes(NotesEvent),
                    Publish(PublishEvent), Shell(ShellEvent), /* per-lane files
                    under cv-core/src/events/, lane-namespaced */ }
```

Rules: commit boundary = event + store mutation + derived-work outbox
atomically; cursor advances **after** commit; derived work idempotent by
`event_id + input_hash`; early-arriving findings buffered per spec.
The cascade paragraph (build-finished → persist IR → rules re-eval →
findings refresh → staleness badges, ordering + replay) is written in
`cv-core` docs before wave 1.

## Determinism (`cv-core::sys`)

```rust
pub trait Clock { fn now(&self) -> Timestamp }        // FixedClock in tests
pub trait IdGen { fn next(&mut self) -> StableId }    // seeded in tests
```

Diagnostics carry `build_version: BuildId` — spans are computed against
that build's bytes; the editor's stale policy is defined, not emergent.

## Engine (`cv-core::engine`) — capability-honest, synchronous

```rust
pub trait Engine {
    fn locate(&self) -> Result<EngineInfo>;              // version, caps probe
    fn capabilities(&self) -> EngineCaps;                // per-OS honesty
    fn snapshot(&self) -> Result<ArtifactSet>;           // disk-truth resync
    fn watch(&self, sink: EventSink) -> Result<WatchHandle>;   // caps-gated
    fn run(&self, cmd: &Verb, sink: EventSink) -> Result<ExitClass>;
    fn write_content(&self, draft: &PageDraft, fp: Fingerprint)
                     -> Result<WriteOutcome>;            // staged+atomic
}
pub struct EngineCaps { pub watch: bool, pub serve: bool,
                        pub authoring: bool, pub writes: bool }
pub enum ExitClass { Ok, ContentFailure, UsageError, IoFailure }  // 0/1/2/3
pub struct Cursor { pub session: SessionId, pub seq: u64 }        // CV-owned
pub struct Fingerprint { pub sha256: Hash, pub mtime: Timestamp } // stolen
                                                                  // from boris-editor
```

`write_content` does a fingerprinted staged write (`*.tmp` + atomic
rename, Windows retry semantics) — **no frontmatter validation in
Rust**; `boris validate` is the judge. `EngineScheduler` serializes
mutating verbs, parallelizes reads, treats a live watch's `dist/` seat
as a held lock.

## Store (`cv-core::store`)

```rust
pub trait Store {
    fn put(&self, ns: Namespace, key: &StableId, doc: &Value) -> Result<()>;
    fn get(&self, ns: Namespace, key: &StableId) -> Result<Option<Value>>;
    fn query(&self, ns: Namespace, pred: &Predicate) -> Result<Vec<Value>>;
}
pub struct Predicate { pub conj: Vec<Term> }   // field op value ONLY —
                                               // no grammar, joins, regex
```

- SQLite = rebuildable index in OS app-data; JSONL in `.cv/` = truth.
- Per-namespace migration tracks `(ns, version)`; no global counter.
- Boris IR is **never** persisted to SQLite — `Arc<GraphDocument>` +
  in-memory `NounAttrRow` scans.

## Audit (`cv-core::rules`)

```rust
pub struct ArtifactSet {               // content-hashed manifest
    pub ir: IrRef, pub html: HtmlRef, pub exports: Vec<ExportRef>,
    pub deploy: TargetDeployProfile,   // base_url, slash policy, robots contract
    pub missing: Vec<ArtifactKind> }   // explicit unavailable inputs
pub struct Rule { pub id: AuditCode, pub severity: Severity,
    pub tier: AuthorityTier,           // NormativeSpec|EngineDocumented|Heuristic
    pub archetypes: Vec<Archetype>,    // trunk|satellite|faq|article|changelog…
    pub check: CheckSpec,              // closed versioned algebra: typed
                                       // selectors + thresholds
    pub remediation: String, pub citation: Citation }
pub struct Finding { pub code: AuditCode, pub tier: AuthorityTier, pub severity: Severity,
    pub status: CheckStatus,           // checked|passed|failed|limited
    pub subject: NounId, pub key: DedupKey,  // (code, subject, hash(target))
    pub evidence: Evidence, pub fix: Option<FixIt> }
```

`DedupKey`'s third component is a hash of the offending target — N
broken links on one page stay N findings; `Heuristic` can never block.

## Publish (`cv-core::publish`)

```rust
pub struct PreflightGrant { pub artifact_set_hash: Hash, pub graph_hash: Hash,
    pub plan_hash: Hash, pub target_cfg_hash: Hash, pub ruleset_hash: Hash,
    pub boris_version: String }        // sealed — publish delivers exactly this
pub enum RunState { Dispatching, Submitted, Unknown, Complete(RunStatus) }
pub enum RunStatus { Complete, Partial, Failed, Incomplete }  // Boris's words
```

Approval persisted **before** dispatch. `Unknown` = crash after contact,
requires reconciliation — never auto-retry. Preflight builds the
**target profile** into its own output dir (never the watch build).

## Boris mirrors (`cv-contracts::boris`)

Serde-only mirrors, version-keyed, `serde(default)` tolerance on
additive fields; unknown variants decode to typed `Unknown` — never
crash on drift. Fixture-decode tests are the entire suite; fixtures are
real captures only (hand-authored Boris JSON is banned).

The publication-profile mirror is `cv_contracts::profile`, keyed exactly
to `boris-publication-profile` schema 1. Engine code decodes that typed
contract rather than traversing untyped JSON. The authority oracle mirror
is `cv_contracts::authority`, keyed to `cv-boris-authority-oracle`
schema 1. That oracle is Capture Vector-owned evidence rather than a
Boris wire format: `scripts/capture-authority-oracle.py` generates it by
running the pinned binary against the real happy corpus, and its embedded
engine version/vcs must equal the engine pin before any output candidate
is validated.

## Content-audit mirrors (`cv-contracts::content_audit`)

Mirrors of pinned `boris-content-audit` JSON output, not product editorial
logic. `report.v2.json` is keyed exactly to `boris-content-audit` schema 2
and is the structured evidence surface for tool provenance, identity and
scope, rollups, density, alignment, typed exceptions, records, missing
coverage, and delta rows. Coverage and alignment vocabularies are typed;
values outside the pinned vocabulary decode as explicit `Unknown` values so
a newer tool is visible rather than silently dropped. Additive object fields
are preserved in `extra`. A wrong format id, schema version, tool id, or
tool release family fails closed with a typed `DecodeError`. Human-readable
exception `detail` strings are evidence for display only and are never
parsed.

`report.json` schema 1 is mirrored only as the byte-preserving previous
report a later audit run can consume for delta comparison. Its source-row
`coverage` remains a legacy comma-encoded string and is deliberately opaque;
Capture Vector must not build product behavior on that encoding. The v1
mirror models the strict input shape upstream accepts for delta input
(required nullable keys, bounded kind/alignment/evidence vocabularies,
unique `source_path` values, source-only coverage strings) and exposes typed
compatibility validation for mode, source-root label, policy digest, and
collection-filter identity. Passing the original bytes to the pinned tool
remains the authoritative validation.

Fixtures are real output from the pinned binary only, under
`fixtures/captures/content-audit/`, with authoring inputs in
`fixtures/corpus-src/content-audit-*`. `scripts/capture-content-audit-fixtures.sh`
runs the pinned tool in a fresh canonical scratch root, replaces that root
in captured argv/stderr with `/CAPTURE_ROOT`, and rewrites
`[content_audit_captures]` plus `[content_audit_captures.files]` through
`scripts/manifest-tables.py`. Missing and malformed policy controls are
transcript-only (exit 4 creates no report). Zero population with zero
exceptions is explicitly not evidence of clean content.

## Content-audit run evidence (`cv-store::content_audit`)

Run evidence lives in the sibling namespace `.cv/content-audit/`, not under
`.cv/audit/`. `.cv/audit/` is the app-owned findings-lifecycle namespace with
its own schema migration authority; tool-owned report trees must not inherit
that stamp or force lifecycle migrations when their layout changes.
`.cv/content-audit/schema.json` is therefore the namespace stamp for this
evidence layout, currently schema 1.

Each attempt is one plain-segment `<run-id>/` directory. Capture Vector-owned
`run.json`, `run.lock`, and `stderr.log` sit beside the tool-owned `out/`,
never inside it: the pinned tool owns `--out` and may atomically replace or
refuse a tree containing foreign files. Every attempt uses a fresh run
directory and fresh `out/`; schema-v1 `report.json` bytes needed as a later
delta input remain in the earlier run's tree and are never copied into or
mutated in the audited source tree. `run.json` format
`cv-content-audit-run` schema 1 records the typed invocation and process
classification: run id, lifecycle, mode/page family, tool identity/source/path
and optional build-info provenance, source root/content root/revision, policy
path hash plus byte digest/length, collection filters, format/fail-on/quiet,
typed argv evidence strings, previous-report linkage, start/finish data, exit class,
artifact observations, artifact sha256/lengths, and stderr sha256/length.
Raw stderr is stored only in the sidecar. The sidecar is capped at the
process adapter's 8 MiB capture bound; larger input is refused rather than
silently treating a prefix as complete stderr. The typed audit adapter has no
secret-bearing flag or free-form argv escape hatch, and callers must not
weaken that boundary by editing secrets into argv.

A record still marked `running` whose per-run lock is no longer held is
reconstructed as interrupted evidence. Reopening never rewrites it as a
finish. Missing or malformed `run.json` bytes are corrupt/unreadable evidence,
not a clean audit. Current tree verification compares regular files under
`out/` with classification-time hashes without decoding report semantics.
The explicit report conditions are `intact`, `superseded` (a newer intact
run exists for the same audit series), `partial` (non-primary artifacts are
missing), `corrupt` (bytes/types/ownership/publication observations no longer
match), `missing` (a format-defining primary report or all of `out/` is absent),
`oversized`, `not_completion_evidence`, and `not_applicable`. For `all`, the
JSON reports, Markdown report, and HTML index are all primary; secondary HTML
assets are partial evidence when absent. A missing primary report is absent
evidence and must never be interpreted as zero findings.

Retention is explicit, never a side effect of scanning. The default policy
retains at most 32 runs and 256 MiB of report-tree bytes (`out/` plus
tool-owned stage/backup partial-tree siblings) when prunable;
a single tree over 64 MiB or 4096 entries is oversized evidence. Oldest
terminal runs are pruned first, while held locks, malformed/active records,
the newest run in each audit series, and the newest intact report in each
series are protected so retention cannot remove the previous report needed
for delta or make a failed current run look clean. Terminal trees above the
per-run byte bound forfeit that protection. Directories containing links are
skipped rather than recursively removed.

## Migration-lab mirrors (`cv-contracts::lab`)

Mirrors of `boris-migration-lab` output, keyed by `(format, schema_version)`
per document role (`report.json`, `inventory.json`, `provenance/<id>.json`,
`provenance_manifest.json`, and the mode-specific manifests). One format id
names a family, so the file's role picks the mirror. Additive fields under
a known version decode; an unknown format or version is a typed
`DecodeError`, never a guess. The shared conversion class
(`exact`/`transformed`/`unsupported`/`human_review`) is `Disposition`; a
value outside it decodes to `Unknown`. Fixtures are pinned-lab captures in
`fixtures/captures/lab/` (`scripts/capture-lab-fixtures.sh`), replayed by
`cv_fixtures::StubLab`.

## Wave-0 must also pin down

- Diagnostic span units (byte vs char vs UTF-16; 0/1-based; CRLF).
- Per-window vs shared `Selection` scope + dirty-close semantics.
- Scale envelope numbers (pages, diagnostics/sec, artifacts).
- The `cv-core` event-cascade paragraph.
