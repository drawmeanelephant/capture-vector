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

## Content-audit pin decision (2026-12-04, amended 2026-12-05)

This section is the owner-facing record of the compatibility decision required
by issue #377. Capture Vector ratifies exactly one upstream
`boris-content-audit` commit for the pinned poetry-report integration and for contract-level
consumption of the generic source-audit artifacts. The commit contains the
upstream slice-0 security and compatibility baseline plus the merged generic
findings/baseline slices through upstream slice 4. It is not a floating
`main` pin. Generic mode is contract evidence only at this stage: Capture
Vector does not yet expose generic-mode execution or a generic audit UI.

| Decision field | Ratified value |
|---|---|
| upstream commit | `b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3` |
| `--version` stdout | exactly `boris-content-audit/0.2.0` plus one LF |
| implementation version | `0.2.0`; schema-v2 `tool.version` is `0.2.0`, and `tool.release_id` is `boris-content-audit/0.2.0` |
| build provenance | one-line `boris-content-audit-build-info` JSON with schema version `1`; acquisition passes the full commit as `vcs-revision` and requires that exact document |
| report contract | poetry reports use format id `boris-content-audit`; schema-v2 `report.v2.json` is the product evidence input, and schema-v1 `report.json` is retained only as the previous-report input for delta comparison. Generic source-audit artifacts use the separate versioned format ids `boris-content-audit-findings`, `boris-content-audit-baseline`, and noncanonical `boris-content-audit-run-cost` |
| Boris grammar provenance | `v2026.11.0` in schema-v2 `tool.boris_grammar_pin` |
| Zig compiler | series `0.17`, with Zig `0.17.1` as the recorded evidence and the upstream minimum at the pin |
| platforms | macOS and Linux only; Windows is unsupported until upstream and Capture Vector each have native evidence |

The exact commit is an acquisition pin. `--version` cannot distinguish two
upstream commits that share the same release id, so the runtime version gate is
an anti-accident check rather than commit proof. `scripts/fetch-content-audit.sh`
checks out the pinned commit, passes that commit to the upstream build as
`-Dvcs-revision`, and verifies `--build-info`. Run and Doctor evidence record
the binary source, path, and raw build-info document without treating short or
dirty local revision spellings as a gate.

The pin is `b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3`. It retains the
slice-0 security, bounded-input, path-ownership, robustness, metadata, and
compatibility baseline ratified for poetry mode and adds upstream's merged
generic findings/population/mechanism/baseline work through slice 4. The
schema-v1 and schema-v2 poetry fixture report bytes are byte-identical under
this pin, which is the compatibility evidence that makes the pin advancement
safe for the existing integration. Generic mode is used to produce real
contract fixtures and headless-ingestion evidence only; Capture Vector does
not yet spawn it as a user-facing audit mode.

### Scope answers

- Root-input workspaces are unsupported. Upstream rejects `--content-root=.`
  as a usage error, and Capture Vector must refuse that workspace shape before
  spawning the tool. The initial integration requires a named content root
  below the project root. Support for root-input workspaces needs a separate
  upstream and product design because report output must not overlap or
  contaminate the audited input. No upstream root-input issue blocks this
  decision because the initial integration excludes that shape rather than
  asking upstream to support it.
- Textile and Cooklang are in scope as explicit one-family poetry-audit runs.
  The Markdown family covers lowercase `.md` and `.mdx`, `--textile` covers
  lowercase `.textile`, and `--cooklang` covers lowercase `.cook`. Boris does
  not mix page families in one compile, and Capture Vector must not treat a
  Textile or Cooklang workspace as an empty Markdown population. Schema-v2
  `page_family` records the selected family.
- There is no remaining identity-or-frontmatter grammar divergence for this
  integration. The audit pin's Boris `v2026.11.0` grammar already contains the
  rule that an entity id must not end in a page extension. In Boris
  `v2026.12.0`, `identity-and-paths.md` is byte-identical to `v2026.11.0`;
  `frontmatter.md` adds only machine-evidence projection prose, and
  `scanner.md` is byte-identical. The audit grammar pin therefore stays
  `v2026.11.0` and must not advance mechanically with the Boris product pin.
- `boris scan` exists in Boris `v2026.12.0`, but the initial integration does
  not consume it. The pinned audit tool does not spawn or require Boris.
  Capture Vector must not use the scan projection as permission to implement a
  second frontmatter or identity parser in Rust.
- Boris `validate` and `check` remain the publication authority. Content-audit
  rows are advisory evidence and never block preflight or publish, even when
  they describe structure that Boris may also reject. Capture Vector does not
  shim the identity grammar in Rust.

### Upstream issue disposition

No open upstream issue blocks this pin. The blocking inputs from the original
decision space are closed and included in the pin:
[boris-content-audit#12](https://github.com/drawmeanelephant/boris-content-audit/issues/12)
(Zig 0.17),
[boris-content-audit#13](https://github.com/drawmeanelephant/boris-content-audit/issues/13)
(the Boris 0.9 identity rule),
[boris-content-audit#14](https://github.com/drawmeanelephant/boris-content-audit/issues/14)
(Textile and Cooklang input modes),
[boris-content-audit#15](https://github.com/drawmeanelephant/boris-content-audit/issues/15)
(contract-input exit classification), and
[boris-content-audit#16](https://github.com/drawmeanelephant/boris-content-audit/issues/16)
(distinguishable build provenance).
[boris-content-audit#19](https://github.com/drawmeanelephant/boris-content-audit/issues/19),
[boris-content-audit#27](https://github.com/drawmeanelephant/boris-content-audit/issues/27),
[boris-content-audit#29](https://github.com/drawmeanelephant/boris-content-audit/issues/29),
[boris-content-audit#30](https://github.com/drawmeanelephant/boris-content-audit/issues/30),
[boris-content-audit#31](https://github.com/drawmeanelephant/boris-content-audit/issues/31),
and
[boris-content-audit#32](https://github.com/drawmeanelephant/boris-content-audit/issues/32)
are also closed before the pin. Together they form the security, contract,
robustness, consumer-workflow, documentation, and path-handling baseline that
ruled out the earlier `9dfec1a9` candidate.
Upstream
[boris-content-audit#20](https://github.com/drawmeanelephant/boris-content-audit/issues/20),
[boris-content-audit#21](https://github.com/drawmeanelephant/boris-content-audit/issues/21),
[boris-content-audit#22](https://github.com/drawmeanelephant/boris-content-audit/issues/22),
and
[boris-content-audit#23](https://github.com/drawmeanelephant/boris-content-audit/issues/23)
are closed generic-mode slices included in the selected commit. They do not
block the poetry integration and are the upstream evidence base for the
generic artifact mirrors consumed here.

Current open upstream issues are non-blocking for this initial integration:

| Upstream issue | Disposition |
|---|---|
| [boris-content-audit#18](https://github.com/drawmeanelephant/boris-content-audit/issues/18), extensible audit-engine epic | Non-blocking for the merged findings/baseline artifact foundation; upstream slices 5-7, including the future canonical run-manifest/overflow contract, remain open coordination. Capture Vector's consumer contract is tracked separately in #395 |
| [boris-content-audit#24](https://github.com/drawmeanelephant/boris-content-audit/issues/24), Textile and Cooklang source-aware inspection | Non-blocking; it concerns deeper generic-mode inspection, while the pinned legacy poetry modes already select `.textile` and `.cook` families explicitly |
| [boris-content-audit#25](https://github.com/drawmeanelephant/boris-content-audit/issues/25), standalone-first consumer integration contract | Non-blocking; the initial integration consumes the pinned schema-v1 and schema-v2 poetry reports directly |
| [boris-content-audit#26](https://github.com/drawmeanelephant/boris-content-audit/issues/26), legacy poetry convergence | Non-blocking; the pin isolates Capture Vector until upstream proves a compatible replacement |
| [boris-content-audit#28](https://github.com/drawmeanelephant/boris-content-audit/issues/28), release plumbing and the missing `v0.2.0` tag | Non-blocking; Capture Vector pins a full commit and verifies exact build provenance rather than depending on a tag or release artifact |
| [boris-content-audit#59](https://github.com/drawmeanelephant/boris-content-audit/issues/59), generic-mode peak memory | Non-blocking for contract decode/fixtures on small pinned corpora, but a blocker to treat generic execution as production-ready at scale; Capture Vector exposes small generic executions as advisory-only evidence, but does not claim production readiness at scale |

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


### Generic source-audit mirrors (`cv-contracts::source_audit`)

`findings.v1.json` is keyed exactly to format id
`boris-content-audit-findings` schema 1 and is the generic evidence envelope:
tool provenance, invocation, source identity, rule-pack identity, input
completeness/truncation evidence, index and bound declarations, per-rule
execution facts, findings, reviewed exceptions, logical populations, and
engine provenance. Because upstream evolves additive revisions inside schema
1, decoding records both schema version and `provenance.engine.findings_revision`;
newer additive keys are retained in `extra`, while required envelope shape,
digest syntax, listed-count consistency, exact format/schema keying, and tool
release consistency fail closed.

Findings are upstream observations, not Capture Vector workflow state.
`finding_id` is the stable identity input for Capture Vector deduplication;
`evidence_digest` is evidence-change input, not identity. Rule ids, modules,
and pack display names are grouping evidence rather than lifecycle identity;
when schema-3 continuity links a new finding id to a previous id, Capture
Vector carries owner lifecycle across that declared edge. Physical occurrences
remain a separate list from logical population declarations/members. Every
physical occurrence preserves upstream's repository path, record id,
collection, block, section path, byte span, line span, column, and population
memberships without reimplementing inspection semantics. `blocking_intent`
is preserved as repository data only; Capture Vector's ingestion represents
it beside an explicit enforcement object whose current policy is
`advisory_only` and whose `blocks_publish` value is false. Any future blocking
behavior requires a Capture Vector/workspace policy and must not be inferred
from the upstream bit.

`baseline.v1.json` is keyed exactly to format id
`boris-content-audit-baseline` schema 1. It mirrors factual rule and finding
delta rows, continuity declarations, evidence digests, and composition data.
`no_longer_observed` is the only delta class that may be mapped to Capture
Vector `fixed`; `introduced`, `unchanged`, and `evidence_changed` are open
observation evidence; `excluded_by_rulepack`, `beyond_finding_cap`, and unknown future classes
produce no lifecycle inference. `rule_instance_changed` and `rule_added` are
open observation evidence when they link a current finding, but produce no
fixed inference for previous-only rows. Capture Vector-owned `open`, `fixed`, `snoozed`
(`ignored` internally), and `wontfix` states remain owner-controlled and are
never written back into upstream artifacts.

`run-cost.v1.json` is keyed exactly to format id `boris-content-audit-run-cost`
schema 1 and requires `canonical: false`. It is a per-run diagnostic manifest
for volume, wall/cpu/allocation/RSS measurements, phases, modules, and index
use. Its timings are not byte-stable, are not finding identity, and must not
be used as correctness or blocking evidence. A future upstream canonical run
manifest or occurrence-overflow artifact is not yet ratified because upstream
slice 6 remains open.

Generic fixtures are real output from the pinned binary over upstream contract
corpora copied into `fixtures/corpus-src/content-audit-{generic,populations,mechanisms,baseline}`.
The baseline capture passes the same script run's real generic
`findings.v1.json` as `--previous-findings`; no previous-findings or baseline
JSON is hand-authored. The headless ingestion fixture lives in
`crates/cv-model/tests/source_audit_ingestion.rs` and proves exact navigation,
physical/logical separation, worklist grouping by rule/pack/collection/
logical population/participant/delta class, conservative lifecycle mapping,
and advisory enforcement representation. The production app consumes the same
projection; it does not reimplement matching, indexing, population, or delta
semantics.

Fixtures are real output from the pinned binary only, under
`fixtures/captures/content-audit/`, with authoring inputs in
`fixtures/corpus-src/content-audit-*`. `scripts/capture-content-audit-fixtures.sh`
runs the pinned tool in a fresh canonical scratch root, replaces that root
in captured argv/stderr with `/CAPTURE_ROOT`, and rewrites
`[content_audit_captures]` plus `[content_audit_captures.files]` through
`scripts/manifest-tables.py`. Missing and malformed policy controls are
transcript-only (exit 4 creates no report). Zero population with zero
exceptions is explicitly not evidence of clean content.

Editorial-policy ownership is app-local: the editable policy for a checkout
lives at `.cv/content-audit-policy.json`. Capture Vector may check only that
this path is workspace-confined, present, regular, readable, non-symlinked,
and within the local file transport bound. It must not parse or validate
policy schema semantics; the pinned audit tool remains authoritative and
malformed input remains exit-4 tool evidence. Creation/import are explicit
atomic no-clobber user actions, byte-preserving because schema-v2
`policy_digest` hashes exact bytes. An absent policy means nothing is
audited; an empty eligibility/poetry policy is an intentional zero population,
never a clean pass. Run orchestration and evidence identity remain later
lanes and must not silently create or edit the policy.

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
