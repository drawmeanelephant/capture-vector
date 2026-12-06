//! Module grammar — the rail/chrome contract every lane renders through.
//! A module owns its state slice and exposes pure *Model data; the shell
//! renders it with generic providers and never matches on module identity.

use cv_contracts::graph::Graph;
use cv_core::diagnostic::Diagnostic;
use serde::Serialize;

/// Fixed rail order. `Extra` holds non-core modules (the wave-0 demo);
/// `Utilities` modules sit in the rail's Utilities group, below and apart
/// from the rest (Migrate); `Utility` modules are not on the rail: the
/// shell opens them by command or from its chrome (Doctor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Slot {
    Pages,
    Research,
    Audit,
    Publish,
    Outputs,
    Activity,
    Extra,
    Utilities,
    Utility,
}

impl Slot {
    pub const CORE: [Slot; 6] = [
        Slot::Pages,
        Slot::Research,
        Slot::Audit,
        Slot::Publish,
        Slot::Outputs,
        Slot::Activity,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Slot::Pages => "Pages",
            Slot::Research => "Research",
            Slot::Audit => "Audit",
            Slot::Publish => "Publish",
            Slot::Outputs => "Outputs",
            Slot::Activity => "Activity",
            Slot::Extra => "Extra",
            Slot::Utilities => "Utilities",
            Slot::Utility => "Utility",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleSpec {
    /// Stable id, also the command namespace (`<id>.<verb>`).
    pub id: &'static str,
    pub title: &'static str,
    pub slot: Slot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Normal,
    Dim,
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NavItem {
    pub key: String,
    pub label: String,
    pub count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct NavModel {
    pub items: Vec<NavItem>,
}

/// One list row. `key` is the stable id handlers resolve by — never the index.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct RowModel {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub badge: Option<Chip>,
    pub tone: Tone,
    /// Severity rail drawn at the row's leading edge.
    pub rail: Option<Tone>,
    /// `title` is a path: a cut drops its start so the file name stays.
    pub path: bool,
}

/// A short status word drawn as a tinted pill; `tone` says what it means.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chip {
    pub text: String,
    pub tone: Tone,
}

impl Chip {
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ReadingLine {
    pub label: Option<String>,
    pub text: String,
    pub tone: Tone,
    pub mono: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ReadingModel {
    pub title: String,
    pub lines: Vec<ReadingLine>,
    /// Ancestor chain, root first.
    pub breadcrumbs: Vec<String>,
    /// Markdown source rendered as a draft sketch — Boris output is
    /// authoritative.
    pub markdown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct InspectorModel {
    /// Status chips above the fields (authority, the publish gate).
    pub badges: Vec<Chip>,
    pub fields: Vec<(String, String)>,
    /// Rendered by one shared surface wherever they appear — the value is
    /// never remapped per module.
    pub diagnostics: Vec<Diagnostic>,
    /// Titled lists (impact, provenance inputs, occurrences).
    pub lists: Vec<(String, Vec<String>)>,
}

/// A module's `nav()` result, built on first read after a change. The
/// owner calls `invalidate` on every `&mut self` path that can change
/// its mailboxes, labels or counts; reads take `&self`, so no read can
/// interleave with a mutation and see a stale model.
#[derive(Debug, Default)]
pub struct NavCache(std::sync::OnceLock<NavModel>);

impl NavCache {
    pub fn get_or_build(&self, build: impl FnOnce() -> NavModel) -> NavModel {
        self.0.get_or_init(build).clone()
    }
    pub fn invalidate(&mut self) {
        self.0.take();
    }
}

/// Click-through target: a row key in another module's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Link {
    pub module: &'static str,
    pub key: String,
    /// Optional mailbox/nav in the target module. `None` preserves the
    /// target module's existing or default mailbox.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nav: Option<&'static str>,
    pub label: String,
}

/// Whether the composition root could establish Boris IR graph authority
/// for this snapshot. `Unknown` is for synthetic snapshots constructed
/// away from the workspace/projection boundary; the other variants are
/// boundary facts, not a reinterpretation of the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GraphProjectionAvailability {
    #[default]
    Unknown,
    Loaded,
    Absent,
    Malformed,
}

/// Evidence about the `graph.json` projection backing one snapshot.
/// Coverage counts compare the scanned content inputs with the frozen
/// graph's own source paths and `source` dependency endpoints. They are
/// disclosed as coverage facts; they do not validate Boris topology.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct GraphProjection {
    pub availability: GraphProjectionAvailability,
    /// Workspace-relative projection path when one was considered, or a
    /// capture label in fixture-backed scenes.
    pub source: Option<String>,
    /// Decode/fallback detail from the projection boundary.
    pub detail: Option<String>,
    /// Scanned page sources not represented by the loaded graph.
    pub uncovered_pages: u64,
    /// Graph node/source-endpoint paths not present in the scanned sources.
    pub missing_sources: u64,
}

impl GraphProjection {
    pub fn stale_coverage(&self) -> bool {
        self.uncovered_pages > 0 || self.missing_sources > 0
    }
}

/// Project state resynced from the engine (`Engine::snapshot` + proof
/// pack). Pure data: the composition root loads it, modules consume it.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct ProjectSnapshot {
    pub epoch: u64,
    /// Compiler identity that produced the outputs (`boris/2026.12.0`).
    pub compiler: Option<String>,
    /// Publication profile target the artifacts belong to.
    pub target: Option<String>,
    pub pages: Vec<PageRecord>,
    pub outputs: Vec<OutputRecord>,
    /// The frozen Boris IR graph backing this snapshot, shared rather than
    /// copied. It is in-memory authority only and is deliberately never
    /// serialized into shell state or the store.
    #[serde(skip_serializing)]
    pub ir_graph: Option<std::sync::Arc<Graph>>,
    /// Boundary evidence for how `ir_graph` was established (or why none
    /// was). This is metadata about files and coverage, not persisted IR.
    pub graph_projection: GraphProjection,
    /// Hashes recorded at the last publish, by output path.
    pub last_publish: Option<PublishMark>,
    /// Directory the outputs' paths are relative to (the built HTML
    /// tree), when the composition root knows it.
    pub artifact_root: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct PageRecord {
    /// Source path relative to the content root — the row key, and the
    /// path Boris diagnostics cite.
    pub path: String,
    /// Graph id as authored (`id:` frontmatter or the content path stem).
    pub id: String,
    /// Whether `id` was authored explicitly in frontmatter. Only explicit
    /// ids are stable identity for provenance: the path-stem fallback
    /// belongs to whatever file happens to sit at that path, so matching
    /// sidecar provenance against it would let an unrelated squatter
    /// inherit a migration's Imported from.
    #[serde(default)]
    pub explicit_id: bool,
    pub title: String,
    pub parent: Option<String>,
    pub tags: Vec<String>,
    /// `(relation, target id)` pairs.
    pub relations: Vec<(String, String)>,
    /// `[[wikilink]]` targets from Boris IR edges; empty before IR coverage.
    pub wikilinks: Vec<String>,
    /// Frontmatter exactly as authored, in source order.
    pub frontmatter: Vec<(String, String)>,
    pub body: String,
    /// Rendered dist path, when the last build wrote one.
    pub output: Option<String>,
    pub fields: FieldSource,
    /// `(mode, source)` from the `.cv/imports/<run>/adoption.json` sidecar
    /// when this page was adopted from a migration run. Provenance lives
    /// in the sidecar only — never in frontmatter.
    pub imported_from: Option<(String, String)>,
}

/// Where a page's display fields (id, title, parent, tags, relations)
/// came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum FieldSource {
    /// The Boris IR graph from the last IR build.
    Boris,
    /// Read from source frontmatter because no Boris IR covers the page
    /// yet: a display guess that Boris may read differently.
    #[default]
    Source,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct OutputRecord {
    pub path: String,
    pub kind: String,
    pub producer: String,
    pub status: String,
    pub required: bool,
    pub bytes: u64,
    pub sha256: String,
    pub format_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct PublishMark {
    pub label: String,
    pub hashes: std::collections::BTreeMap<String, String>,
}

mod ports;
mod registry;

pub use ports::{
    ActivationPort, CommandPort, ContentAuditEvidencePort, DialogPort, EventIngestPort,
    ImportHandoffPort, LinkAuditEvidencePort, NounAttrProjectionPort, NounProjectionPort,
    RailBadgePort, ReadingLinkPort, RowReferencePort, SelectionInputPort, SnapshotLoadPort,
    StableNounProjectionPort, ViewportPort,
};
pub use registry::{ModuleEntry, ModuleRegistration, RegisteredModule, Registry, RegistryError};

/// A lane module's core mailbox contract. Pure: no rune, no IO, no process
/// spawning. Everything beyond these rendering primitives is an explicit
/// capability port selected at registration time.
pub trait Module {
    fn spec(&self) -> ModuleSpec;
    fn nav(&self) -> NavModel;
    fn list_len(&self, nav: Option<&str>) -> usize;
    fn row(&self, nav: Option<&str>, index: usize) -> RowModel;
    /// Index of the first row in `nav` whose key is `key`. The default
    /// builds every row; modules with large lists answer from an index.
    fn index_of_key(&self, nav: Option<&str>, key: &str) -> Option<usize> {
        (0..self.list_len(nav)).find(|&i| self.row(nav, i).key == key)
    }
    fn reading(&self, key: &str) -> ReadingModel;
    fn inspector(&self, key: &str) -> InspectorModel;
}
