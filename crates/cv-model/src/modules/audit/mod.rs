//! Audit — the Findings mailbox (L4 §6, minimal slice). Every
//! `BuildFinished` re-evaluates the shipped rule packs (`cv-rules::eval`,
//! pure) over the build's artifact set; findings carry the lifecycle
//! `open → fixed | ignored (snoozed) | wontfix`, keyed by
//! `DedupKey = code + subject + hash(target)`, so a finding that re-emits
//! on the next build keeps its snooze. Lifecycle transitions persist
//! through an injected [`AuditPort`] (the `.cv/audit/` sidecar on disk).
//!
//! Heuristic-tier findings are advisory: they never count as blocking
//! (`AuditFinding::blocks_publish` → `AuthorityTier::may_block`).

use crate::command::{CommandSpec, ContentAuditJob, ContentAuditMode, Intent};
use crate::module::{
    Chip, InspectorModel, Link, Module, ModuleRegistration, ModuleSpec, NavCache, NavItem,
    NavModel, OutputRecord, ProjectSnapshot, ReadingLine, ReadingModel, Registry, RowModel, Slot,
    Tone,
};
use crate::module::{
    CommandPort, ContentAuditEvidencePort, EventIngestPort, LinkAuditEvidencePort,
    NounAttrProjectionPort, NounProjectionPort, RailBadgePort, RowReferencePort,
    SelectionInputPort, SnapshotLoadPort,
};
use cv_core::diagnostic::{Diagnostic, Severity as DiagnosticSeverity};
use cv_core::events::engine::EngineEvent;
use cv_core::events::{AppEvent, Envelope};
use cv_core::id::{AccountId, AttrValue, NounAttrRow, NounId, NounKind, StableId, noun_kind};
use cv_core::rules::{
    ArtifactKind, AuthorityTier, CheckStatus, DedupKey, FindingLifecycle, Severity,
};
use cv_core::store::{SmartFilter, SmartFilterLoad};
use cv_core::sys::Hash;
use cv_rules::{ArtifactSet, AuditFinding, Export, HtmlPage, IrGraph, Ruleset, boris_check};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

mod content_audit;
mod control;
mod evidence_merge;
mod filter;
mod ingest;
mod nav;
mod references;
mod source_audit;

pub use content_audit::{
    CONTENT_AUDIT_AUTHORITY, CONTENT_AUDIT_PACK, ContentAuditCompleteRun, ContentAuditDeltaBasis,
    ContentAuditEvidence, ContentAuditFailedRun, ContentAuditStaleness,
};
pub use filter::{
    FILTER_APPLY, FILTER_BUILD, FILTER_CLEAR, FILTER_DELETE, FILTER_SAVE, filter_view_key,
};
pub use source_audit::{
    LifecycleEvidence, SOURCE_AUDIT_CODE, SOURCE_AUDIT_PACK, SourceAuditCompleteRun,
    SourceAuditEnforcement, SourceAuditProjection, SourceAuditWorklists,
    lifecycle_evidence_for_row, merge_source_audit, project_source_audit,
};

pub const ID: &str = "audit";
pub const CONTENT_AUDIT_NAV: &str = "content-audit";
pub const CONTENT_AUDIT_RUN_KEY: &str = "content-audit:run";
pub const CONTENT_AUDIT_REPORT_KEY: &str = "content-audit:latest";
pub const SOURCE_AUDIT_RUN_KEY: &str = "content-audit:source-run";
pub const SOURCE_AUDIT_REPORT_KEY: &str = "content-audit:source-latest";
pub const SOURCE_WORKLIST_PREFIX: &str = "content-audit:source-worklist:";

/// Packs evaluated on every build: the full shipped v1 set minus
/// `targets`, whose canonical/parity checks need a deploy profile
/// (`base_url`) the build snapshot does not carry — without one every
/// `targets` rule would only report "not checked".
pub const DEFAULT_PACKS: &[&str] = &["a11y-content", "aeo-llm", "seo-core"];

pub fn default_ruleset() -> Ruleset {
    let all = Ruleset::v1();
    let mut out = all.clone();
    for p in all.packs() {
        if !DEFAULT_PACKS.contains(&p.meta.id.as_str()) {
            out = out.without_pack(&p.meta.id);
        }
    }
    out
}

/// IO boundary: artifact bytes in, lifecycle transitions out.
pub trait AuditPort {
    /// Bytes of `rel` (an artifact-index path) under the build's `root`.
    fn read(&self, root: &str, rel: &str) -> Result<Vec<u8>, String>;
    /// Persisted lifecycle per key (last transition wins).
    fn lifecycle(&mut self) -> Result<Vec<(DedupKey, FindingLifecycle)>, String>;
    fn record(&mut self, key: &DedupKey, to: FindingLifecycle) -> Result<(), String>;
    fn filters(&mut self) -> Result<SmartFilterLoad, String>;
    fn save_filter(&mut self, filter: &SmartFilter) -> Result<(), String>;
    fn delete_filter(&mut self, id: &StableId) -> Result<(), String>;
    fn describe(&self) -> String;
}

/// In-memory port: `files` by artifact path (root ignored); transitions
/// land in `records`.
#[derive(Default)]
pub struct MemoryPort {
    pub files: BTreeMap<String, Vec<u8>>,
    pub records: Vec<(DedupKey, FindingLifecycle)>,
    pub filters: Vec<SmartFilter>,
}

impl AuditPort for MemoryPort {
    fn read(&self, _root: &str, rel: &str) -> Result<Vec<u8>, String> {
        self.files
            .get(rel)
            .cloned()
            .ok_or_else(|| format!("{rel}: not available"))
    }
    fn lifecycle(&mut self) -> Result<Vec<(DedupKey, FindingLifecycle)>, String> {
        Ok(self.records.clone())
    }
    fn record(&mut self, key: &DedupKey, to: FindingLifecycle) -> Result<(), String> {
        self.records.push((key.clone(), to));
        Ok(())
    }
    fn filters(&mut self) -> Result<SmartFilterLoad, String> {
        Ok(SmartFilterLoad {
            filters: self.filters.clone(),
            warning: None,
        })
    }
    fn save_filter(&mut self, filter: &SmartFilter) -> Result<(), String> {
        if let Some(existing) = self.filters.iter_mut().find(|f| f.id == filter.id) {
            *existing = filter.clone();
        } else {
            self.filters.push(filter.clone());
        }
        Ok(())
    }
    fn delete_filter(&mut self, id: &StableId) -> Result<(), String> {
        self.filters.retain(|f| f.id != *id);
        Ok(())
    }
    fn describe(&self) -> String {
        "in memory".into()
    }
}

mod policy;
pub use policy::{
    CANCEL_CONTENT_AUDIT, CONTENT_AUDIT_COLLECTIONS, ContentAuditControl, ContentAuditPolicyPort,
    ContentAuditToolState, EMPTY_STARTER_POLICY, EMPTY_STARTER_RULE_PACK, LatestContentAudit,
    MemoryPolicyPort, OPEN_CONTENT_AUDIT_REPORT, OPEN_SOURCE_AUDIT_FINDINGS, POLICY_IMPORT,
    POLICY_PATH, POLICY_SETUP, PolicyCollectionHints, PolicyFileState, PolicyStatus,
    RULE_PACK_PATH, RUN_CONTENT_AUDIT, RUN_CONTENT_AUDIT_SCOPED, RUN_SOURCE_AUDIT, RulePackStatus,
    SOURCE_AUDIT_IMPORT, SOURCE_AUDIT_SETUP, collection_hints, policy_explanation,
};

thread_local! {
    static SEED: RefCell<Option<Box<dyn AuditPort>>> = const { RefCell::new(None) };
    static POLICY_SEED: RefCell<Option<Box<dyn ContentAuditPolicyPort>>> = const { RefCell::new(None) };
}

/// Composition-root hook: the next `register` on this thread uses `port`.
pub fn install(port: Box<dyn AuditPort>) {
    SEED.with(|s| *s.borrow_mut() = Some(port));
}

pub fn install_policy(port: Box<dyn ContentAuditPolicyPort>) {
    POLICY_SEED.with(|s| *s.borrow_mut() = Some(port));
}

pub fn register(r: &mut Registry) {
    let port = SEED
        .with(|s| s.borrow_mut().take())
        .unwrap_or_else(|| Box::new(MemoryPort::default()));
    let policy = POLICY_SEED
        .with(|s| s.borrow_mut().take())
        .unwrap_or_else(|| Box::new(MemoryPolicyPort::default()));
    r.register(
        ModuleRegistration::new(AuditModule::with_policy(port, default_ruleset(), policy))
            .with_event_ingest()
            .with_snapshot_load()
            .with_noun_projection()
            .with_noun_attr_projection()
            .with_selection_input()
            .with_dialogs()
            .with_link_audit_evidence()
            .with_content_audit_evidence()
            .with_row_references()
            .with_rail_badge()
            .build(),
    )
    .expect("audit module id is unique");
}

/// Stable row key for a dedup key.
pub fn key_id(k: &DedupKey) -> String {
    format!(
        "{}|{}:{}|{}",
        k.code,
        k.subject.kind.as_str(),
        k.subject.stable.0,
        k.target_hash.to_hex()
    )
}

/// `(code, subject stable id)` of a [`key_id`]; `None` for any other text.
pub fn parse_key_id(id: &str) -> Option<(&str, &str)> {
    let (code, rest) = id.split_once('|')?;
    let (subject, hex) = rest.rsplit_once('|')?;
    let (_kind, stable) = subject.split_once(':')?;
    let hex_ok = hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    (hex_ok && !code.is_empty()).then_some((code, stable))
}

pub fn lifecycle_label(l: FindingLifecycle) -> &'static str {
    match l {
        FindingLifecycle::Open => "open",
        FindingLifecycle::Fixed => "fixed",
        FindingLifecycle::Ignored => "snoozed",
        FindingLifecycle::Wontfix => "won't fix",
    }
}

fn severity_label(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

fn tier_label(t: AuthorityTier) -> &'static str {
    match t {
        AuthorityTier::NormativeSpec => "normative spec",
        AuthorityTier::EngineDocumented => "engine documented",
        AuthorityTier::Heuristic => "heuristic (advisory)",
    }
}

/// One migration-lab link-audit row, already decoded at the composition
/// root. It is evidence vocabulary only; the lab remains the semantics owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkAuditEvidence {
    pub source: String,
    pub target: String,
    pub line: u64,
    pub kind: String,
    pub reason: String,
}

/// Pack name utility link-audit rows are filed under. Every row is
/// Heuristic by construction and therefore can never block publishing.
pub const LINK_AUDIT_PACK: &str = "migration-lab-link-audit";

/// Compiler diagnostics emitted by Boris build events. The original
/// `Diagnostic` value stays on the entry; the finding shape is only the
/// mailbox/lifecycle projection.
pub const COMPILER_PACK: &str = "boris-compiler";

const MERGE_DRIVEN_PACKS: &[&str] = &[
    boris_check::PACK,
    LINK_AUDIT_PACK,
    CONTENT_AUDIT_PACK,
    SOURCE_AUDIT_PACK,
    COMPILER_PACK,
];

pub struct Entry {
    pub id: String,
    pub af: AuditFinding,
    pub state: FindingLifecycle,
    pub diagnostic: Option<Diagnostic>,
}

impl Entry {
    fn new(id: String, af: AuditFinding, state: FindingLifecycle) -> Self {
        Self {
            id,
            af,
            state,
            diagnostic: None,
        }
    }

    fn failed(&self) -> bool {
        self.af.finding.status == CheckStatus::Failed
    }

    fn blocks_publish(&self) -> bool {
        self.state != FindingLifecycle::Fixed && self.af.blocks_publish()
    }
}

/// Counts of the newest refresh (`AuditEvent::FindingsRefreshed` shape).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refresh {
    pub opened: u32,
    pub fixed: u32,
    pub carried: u32,
}

pub struct AuditModule {
    port: Box<dyn AuditPort>,
    policy: Box<dyn ContentAuditPolicyPort>,
    control: ContentAuditControl,
    policy_status: PolicyStatus,
    rule_pack_status: RulePackStatus,
    source_worklists: SourceAuditWorklists,
    running: Option<ContentAuditJob>,
    next_run_sequence: u64,
    rules: Ruleset,
    snap: ProjectSnapshot,
    page_paths: BTreeMap<String, usize>,
    entries: Vec<Entry>,
    nav_cache: NavCache,
    positions: BTreeMap<String, usize>,
    compiler_ids: BTreeSet<String>,
    views: BTreeMap<String, Vec<usize>>,
    /// Persisted non-default lifecycle by key id.
    overrides: BTreeMap<String, FindingLifecycle>,
    hashes: Option<(Hash, Hash)>,
    refresh: Option<Refresh>,
    saved_filters: Vec<SmartFilter>,
    filter_draft: Vec<cv_core::store::Term>,
    filter_error: Option<String>,
    current_build: Option<String>,
    /// Artifacts that could not be read for the newest evaluation.
    unreadable: Vec<String>,
    /// The newest build failed: findings are from the last good one.
    stale: bool,
    store_error: Option<String>,
    selected: Option<String>,
}

const FIXED_VIEWS: &[(&str, &str)] = &[
    ("open", "Open"),
    ("blocking", "Blocking"),
    ("error", "Errors"),
    ("warning", "Warnings"),
    ("info", "Info"),
    ("snoozed", "Snoozed"),
    ("wontfix", "Won't fix"),
    ("fixed", "Fixed"),
    ("limited", "Not checked"),
];

impl AuditModule {
    pub fn new(port: Box<dyn AuditPort>, rules: Ruleset) -> Self {
        Self::with_policy(port, rules, Box::new(MemoryPolicyPort::default()))
    }

    pub fn with_policy(
        mut port: Box<dyn AuditPort>,
        rules: Ruleset,
        mut policy: Box<dyn ContentAuditPolicyPort>,
    ) -> Self {
        let mut overrides = BTreeMap::new();
        let store_error = match port.lifecycle() {
            Ok(v) => {
                for (k, l) in v {
                    if l == FindingLifecycle::Open {
                        overrides.remove(&key_id(&k));
                    } else {
                        overrides.insert(key_id(&k), l);
                    }
                }
                None
            }
            Err(e) => Some(e),
        };
        let control = policy.control();
        let policy_status = policy
            .status()
            .unwrap_or_else(|_| PolicyStatus::new(PolicyFileState::Absent));
        let rule_pack_status = policy
            .rule_pack_status()
            .unwrap_or_else(|_| RulePackStatus::new(PolicyFileState::Absent));
        let (saved_filters, filter_error) = match port.filters() {
            Ok(load) => (load.filters, load.warning),
            Err(e) => (Vec::new(), Some(e)),
        };
        let mut m = Self {
            port,
            policy,
            control,
            policy_status,
            rule_pack_status,
            source_worklists: SourceAuditWorklists::default(),
            running: None,
            next_run_sequence: 1,
            rules,
            snap: ProjectSnapshot::default(),
            page_paths: BTreeMap::new(),
            entries: Vec::new(),
            nav_cache: NavCache::default(),
            positions: BTreeMap::new(),
            compiler_ids: BTreeSet::new(),
            views: BTreeMap::new(),
            overrides,
            hashes: None,
            refresh: None,
            saved_filters,
            filter_draft: Vec::new(),
            filter_error,
            current_build: None,
            unreadable: Vec::new(),
            stale: false,
            store_error,
            selected: None,
        };
        m.reindex();
        m
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn refresh(&self) -> Option<Refresh> {
        self.refresh
    }

    pub fn open_count(&self) -> usize {
        self.views.get("open").map_or(0, Vec::len)
    }

    /// Assemble the build's artifact set from the snapshot's artifact index.
    pub fn artifact_set(&self) -> (ArtifactSet, Vec<String>) {
        let mut b = ArtifactSet::builder().account(AccountId("local".into()));
        let mut errs = Vec::new();
        let root = self.snap.artifact_root.as_deref();
        let read = |o: &OutputRecord| match root {
            Some(r) => self.port.read(r, &o.path),
            None => Err(format!("{}: no artifact root", o.path)),
        };
        let pages: Vec<&OutputRecord> = self
            .snap
            .outputs
            .iter()
            .filter(|o| o.kind == "html-page")
            .collect();
        if pages.is_empty() {
            b = b.not_emitted(ArtifactKind::Html);
        }
        let mut html_missing = false;
        for o in pages {
            let entity = self
                .snap
                .pages
                .iter()
                .find(|p| p.output.as_deref() == Some(o.path.as_str()))
                .map(|p| p.id.as_str());
            match read(o).and_then(|bytes| {
                HtmlPage::parse(entity, &o.path, &bytes).map_err(|e| e.to_string())
            }) {
                Ok(p) => b = b.page(p),
                Err(e) => {
                    html_missing = true;
                    errs.push(e);
                }
            }
        }
        if html_missing {
            b = b.missing(ArtifactKind::Html);
        }
        type Parse = fn(&str, &[u8]) -> Result<Export, cv_rules::Error>;
        let exports: [(ArtifactKind, &str, &str, Parse); 6] = [
            (
                ArtifactKind::Sitemap,
                "sitemap",
                ".xml",
                Export::sitemap_xml,
            ),
            (ArtifactKind::Rss, "rss", ".xml", Export::rss_xml),
            (ArtifactKind::Llms, "llms", ".txt", Export::llms_txt),
            (
                ArtifactKind::Rag,
                "rag",
                ".jsonl",
                Export::rag_catalog_jsonl,
            ),
            (
                ArtifactKind::ContextBundle,
                "context",
                ".jsonl",
                Export::context_bundle_jsonl,
            ),
            (
                ArtifactKind::RobotsTxt,
                "robots",
                ".txt",
                Export::robots_txt,
            ),
        ];
        for (kind, class, ext, parse) in exports {
            let hit = self.snap.outputs.iter().find(|o| {
                o.path.ends_with(ext)
                    && if class == "robots" {
                        o.path == "robots.txt"
                    } else {
                        super::outputs::class(o) == class
                    }
            });
            let Some(o) = hit else {
                b = b.not_emitted(kind);
                continue;
            };
            match read(o).and_then(|bytes| parse(&o.path, &bytes).map_err(|e| e.to_string())) {
                Ok(e) => b = b.export(e),
                Err(e) => {
                    errs.push(e);
                    b = b.missing(kind);
                }
            }
        }
        match self
            .snap
            .outputs
            .iter()
            .find(|o| super::outputs::class(o) == "ir")
        {
            None => b = b.not_emitted(ArtifactKind::Ir),
            Some(o) => {
                match read(o).and_then(|bytes| {
                    IrGraph::from_json(&o.path, &bytes).map_err(|e| e.to_string())
                }) {
                    Ok(g) => b = b.ir(g),
                    Err(e) => {
                        errs.push(e);
                        b = b.missing(ArtifactKind::Ir);
                    }
                }
            }
        }
        (b.build(), errs)
    }

    fn evaluate(&mut self) {
        let (set, errs) = self.artifact_set();
        let report = cv_rules::eval(&set, &self.rules);
        let limited: BTreeSet<String> =
            report.limited().map(|af| af.finding.code.clone()).collect();
        self.unreadable = errs;
        self.stale = false;
        self.hashes = Some((report.artifact_set_hash, report.ruleset_hash));
        let mut prev: BTreeMap<String, Entry> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(|e| (e.id.clone(), e))
            .collect();
        let mut r = Refresh::default();
        let mut next = Vec::with_capacity(report.findings.len());
        for af in report.findings {
            let id = key_id(&af.finding.key);
            let before = prev.remove(&id);
            let state = self
                .overrides
                .get(&id)
                .copied()
                .unwrap_or(FindingLifecycle::Open);
            if af.finding.status == CheckStatus::Failed {
                match before {
                    Some(b) if b.failed() && b.state != FindingLifecycle::Fixed => r.carried += 1,
                    _ => r.opened += 1,
                }
            }
            next.push(Entry::new(id, af, state));
        }
        for (_, mut e) in prev {
            // Merge-driven findings change only when their owning pack merges again.
            if MERGE_DRIVEN_PACKS.contains(&e.af.pack.as_str()) {
                next.push(e);
                continue;
            }
            if !e.failed() {
                continue;
            }
            if limited.contains(&e.af.finding.code) {
                self.stale = true;
                if e.state != FindingLifecycle::Fixed {
                    r.carried += 1;
                }
                next.push(e);
                continue;
            }
            if e.state != FindingLifecycle::Fixed {
                r.fixed += 1;
            }
            e.state = FindingLifecycle::Fixed;
            next.push(e);
        }
        sort_entries(&mut next);
        self.entries = next;
        self.refresh = Some(r);
        self.reindex();
    }

    fn reindex(&mut self) {
        self.nav_cache.invalidate();
        let mut v: BTreeMap<String, Vec<usize>> = FIXED_VIEWS
            .iter()
            .map(|(k, _)| ((*k).to_string(), Vec::new()))
            .collect();
        for p in self.rules.packs() {
            v.insert(format!("pack:{}", p.meta.id), Vec::new());
        }
        for filter in &self.saved_filters {
            v.insert(filter_view_key(&filter.id), Vec::new());
        }
        for (i, e) in self.entries.iter().enumerate() {
            let f = &e.af.finding;
            if !self.saved_filters.is_empty() {
                let row = self.entry_attr_row(e);
                for filter in &self.saved_filters {
                    if filter.predicate.matches(&row) {
                        v.entry(filter_view_key(&filter.id)).or_default().push(i);
                    }
                }
            }
            let mut push = |k: String| v.entry(k).or_default().push(i);
            if !e.failed() {
                push("limited".into());
                continue;
            }
            match e.state {
                FindingLifecycle::Open => {
                    push("open".into());
                    push(severity_label(e.af.finding.severity()).into());
                    if e.blocks_publish() {
                        push("blocking".into());
                    }
                }
                FindingLifecycle::Ignored => push("snoozed".into()),
                FindingLifecycle::Wontfix => push("wontfix".into()),
                FindingLifecycle::Fixed => {
                    push("fixed".into());
                    continue;
                }
            }
            push(format!("pack:{}", e.af.pack));
            push(format!("rule:{}", f.code));
            push(format!("noun:{}", f.subject.stable.0));
        }
        self.positions = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
        self.compiler_ids = self
            .entries
            .iter()
            .filter(|e| e.af.pack == COMPILER_PACK)
            .map(|e| e.id.clone())
            .collect();
        self.views = v;
    }

    fn view(&self, nav: Option<&str>) -> &[usize] {
        self.views
            .get(nav.unwrap_or("open"))
            .map_or(&[], Vec::as_slice)
    }

    fn entry(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == key)
    }

    fn transition(&mut self, to: FindingLifecycle) -> Vec<Intent> {
        let Some(key) = self.selected.clone() else {
            return vec![Intent::Outcome("Select a finding first".into())];
        };
        let Some(i) = self.entries.iter().position(|e| e.id == key) else {
            return vec![Intent::Outcome("Select a finding first".into())];
        };
        let e = &self.entries[i];
        if !e.failed() || e.state == FindingLifecycle::Fixed {
            return vec![Intent::Outcome(format!(
                "{} is {} — nothing to change",
                e.af.finding.code,
                if e.failed() { "fixed" } else { "not checked" }
            ))];
        }
        if e.state == to {
            return vec![];
        }
        let dk = e.af.finding.key.clone();
        let code = e.af.finding.code.clone();
        self.entries[i].state = to;
        if to == FindingLifecycle::Open {
            self.overrides.remove(&key);
        } else {
            self.overrides.insert(key, to);
        }
        self.reindex();
        let msg = format!("{code} → {}", lifecycle_label(to));
        match self.port.record(&dk, to) {
            Ok(()) => {
                self.store_error = None;
                vec![Intent::Outcome(msg)]
            }
            Err(err) => {
                let s = format!("{msg} (not saved: {err})");
                self.store_error = Some(err);
                vec![Intent::Outcome(s)]
            }
        }
    }

    fn notes(&self) -> Vec<ReadingLine> {
        let warn = |t: String| ReadingLine {
            label: Some("note".into()),
            text: t,
            tone: Tone::Warn,
            mono: false,
        };
        let mut out = Vec::new();
        if self.stale {
            out.push(warn(
                "findings include results from the last good build".into(),
            ));
        }
        if !self.unreadable.is_empty() {
            out.push(warn(format!(
                "{} artifact(s) unreadable — their rules are not checked: {}",
                self.unreadable.len(),
                self.unreadable.join("; ")
            )));
        }
        if let Some(e) = &self.store_error {
            out.push(warn(format!("lifecycle sidecar unavailable: {e}")));
        }
        if let Some(e) = &self.filter_error {
            out.push(warn(format!("smart-filter store: {e}")));
        }
        out
    }
}

fn content_audit_population_key(af: &AuditFinding) -> Option<&str> {
    af.finding
        .evidence
        .detail
        .as_ref()?
        .get("population")?
        .get("key")?
        .as_str()
}

fn preserve_content_audit_population(af: &mut AuditFinding, prior: &AuditFinding) {
    let population = prior
        .finding
        .evidence
        .detail
        .as_ref()
        .and_then(|detail| detail.get("population"))
        .cloned();
    if let (Some(population), Some(detail)) = (
        population,
        af.finding
            .evidence
            .detail
            .as_mut()
            .and_then(|v| v.as_object_mut()),
    ) {
        detail.insert("population".into(), population);
    }
}

fn json_detail_text(detail: &serde_json::Value, key: &str) -> Option<String> {
    match detail.get(key)? {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        value => serde_json::to_string(value).ok(),
    }
}

fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        let k = |e: &Entry| {
            (
                e.af.pack.clone(),
                e.af.finding.code.clone(),
                e.af.finding.subject.clone(),
                e.af.finding.key.target_hash,
            )
        };
        k(a).cmp(&k(b))
    });
}

impl Module for AuditModule {
    fn spec(&self) -> ModuleSpec {
        ModuleSpec {
            id: ID,
            title: "Audit",
            slot: Slot::Audit,
        }
    }

    fn nav(&self) -> NavModel {
        self.nav_cache.get_or_build(|| self.build_nav())
    }
    fn list_len(&self, nav: Option<&str>) -> usize {
        if nav == Some(CONTENT_AUDIT_NAV) {
            return 4 + self.source_worklist_rows().len();
        }
        let len = self.view(nav).len();
        if len == 0
            && nav.is_some_and(|key| {
                self.saved_filters
                    .iter()
                    .any(|filter| filter_view_key(&filter.id) == key)
            })
        {
            1
        } else {
            len
        }
    }

    fn row(&self, nav: Option<&str>, i: usize) -> RowModel {
        if nav == Some(CONTENT_AUDIT_NAV) {
            return match i {
                0 => self.control_row(),
                1 => self.report_row(),
                2 => self.source_control_row(),
                3 => self.source_report_row(),
                _ => self
                    .source_worklist_rows()
                    .into_iter()
                    .nth(i.saturating_sub(4))
                    .unwrap_or_default(),
            };
        }
        let Some(e) = self.view(nav).get(i).map(|&j| &self.entries[j]) else {
            if i == 0
                && nav.is_some_and(|key| {
                    self.saved_filters
                        .iter()
                        .any(|filter| filter_view_key(&filter.id) == key)
                })
            {
                return RowModel {
                    key: format!("empty-filter:{}", nav.unwrap_or_default()),
                    title: "No matching findings".into(),
                    detail: "The saved conjunction currently matches no Audit rows".into(),
                    badge: Some(Chip::new("empty", Tone::Dim)),
                    tone: Tone::Dim,
                    rail: None,
                    path: false,
                };
            }
            return RowModel::default();
        };
        let f = &e.af.finding;
        let failed = e.failed();
        let severity = match f.severity() {
            Severity::Error => Tone::Error,
            Severity::Warning => Tone::Warn,
            Severity::Info => Tone::Normal,
        };
        let subject_title = e
            .diagnostic
            .as_ref()
            .and_then(|d| d.span.as_ref())
            .map(|span| span.path.clone())
            .unwrap_or_else(|| f.subject.stable.0.clone());
        RowModel {
            key: e.id.clone(),
            title: format!("{} · {}", f.code, subject_title),
            detail: f.evidence.summary.clone(),
            badge: Some(if failed {
                let stale = self.entry_stale(e);
                Chip::new(
                    if stale {
                        format!("{} · stale", lifecycle_label(e.state))
                    } else {
                        lifecycle_label(e.state).into()
                    },
                    match e.state {
                        _ if stale => Tone::Dim,
                        FindingLifecycle::Open => severity,
                        FindingLifecycle::Fixed => Tone::Ok,
                        FindingLifecycle::Ignored | FindingLifecycle::Wontfix => Tone::Dim,
                    },
                )
            } else {
                Chip::new("not checked", Tone::Dim)
            }),
            tone: match e.state {
                _ if !failed => Tone::Dim,
                FindingLifecycle::Fixed => Tone::Ok,
                FindingLifecycle::Ignored | FindingLifecycle::Wontfix => Tone::Dim,
                FindingLifecycle::Open => Tone::Normal,
            },
            rail: Some(if failed { severity } else { Tone::Dim }),
            path: false,
        }
    }

    fn index_of_key(&self, nav: Option<&str>, key: &str) -> Option<usize> {
        if nav == Some(CONTENT_AUDIT_NAV) {
            return match key {
                CONTENT_AUDIT_RUN_KEY => Some(0),
                CONTENT_AUDIT_REPORT_KEY => Some(1),
                SOURCE_AUDIT_RUN_KEY => Some(2),
                SOURCE_AUDIT_REPORT_KEY => Some(3),
                _ => self
                    .source_worklist_rows()
                    .iter()
                    .position(|row| row.key == key)
                    .map(|i| i + 4),
            };
        }
        if key.starts_with("empty-filter:")
            && nav.is_some_and(|nav| key == format!("empty-filter:{nav}"))
        {
            return Some(0);
        }
        self.view(nav)
            .iter()
            .position(|&j| self.entries[j].id == key)
    }

    fn reading(&self, key: &str) -> ReadingModel {
        if key == CONTENT_AUDIT_RUN_KEY {
            return self.control_reading();
        }
        if key == CONTENT_AUDIT_REPORT_KEY {
            return self.report_reading();
        }
        if key == SOURCE_AUDIT_RUN_KEY {
            return self.source_control_reading();
        }
        if key == SOURCE_AUDIT_REPORT_KEY {
            return self.source_report_reading();
        }
        if key.starts_with(SOURCE_WORKLIST_PREFIX) {
            return self.source_worklist_reading(key);
        }
        let Some(e) = self.entry(key) else {
            return ReadingModel {
                title: key.into(),
                lines: self.notes(),
                ..Default::default()
            };
        };
        let f = &e.af.finding;
        let line = |l: &str, t: String, mono| ReadingLine {
            label: Some(l.into()),
            text: t,
            tone: Tone::Normal,
            mono,
        };
        let mut lines = vec![
            line("subject", f.subject.stable.0.clone(), true),
            line("finding", f.evidence.summary.clone(), false),
            line(
                "lifecycle",
                if e.failed() {
                    lifecycle_label(e.state).into()
                } else {
                    "not checked".into()
                },
                false,
            ),
            line(
                "severity",
                severity_label(e.af.finding.severity()).into(),
                false,
            ),
            line("authority", tier_label(f.tier).into(), false),
            ReadingLine {
                label: Some("publish".into()),
                text: if e.blocks_publish() {
                    "blocks publishing".into()
                } else {
                    "advisory — does not block publishing".into()
                },
                tone: if e.blocks_publish() {
                    Tone::Error
                } else {
                    Tone::Normal
                },
                mono: false,
            },
        ];
        if let Some(fix) = &f.fix {
            lines.push(line("fix", fix.description.clone(), false));
        }
        if let Some(d) = &e.diagnostic {
            lines.push(line("compiler diagnostic", d.message.clone(), false));
            lines.push(line(
                "severity emitted",
                format!("{:?}", d.severity).to_lowercase(),
                false,
            ));
            if let Some(build) = &d.build_version {
                lines.push(line("build", build.0.clone(), true));
            }
            lines.push(line(
                "freshness",
                if self.entry_stale(e) {
                    "stale"
                } else {
                    "fresh"
                }
                .into(),
                false,
            ));
            if let Some(span) = &d.span {
                lines.push(line(
                    "span",
                    format!(
                        "{}:{}:{}-{}:{}",
                        span.path, span.line, span.col, span.line, span.col
                    ),
                    true,
                ));
            }
        }
        if e.af.pack == CONTENT_AUDIT_PACK {
            lines.push(line(
                "source",
                "boris-content-audit report.v2.json (schema 2)".into(),
                false,
            ));
            if let Some(detail) = &f.evidence.detail {
                for (label, key) in [
                    ("tool", "tool"),
                    ("run", "run_id"),
                    ("policy digest", "policy_digest"),
                    ("scope", "scope"),
                    ("lifecycle population", "population"),
                    ("latest population", "latest_population"),
                    ("staleness", "staleness"),
                    ("delta basis", "delta_basis"),
                    ("evidence", "evidence_path"),
                    ("attribution", "attribution_detail"),
                ] {
                    if let Some(text) = json_detail_text(detail, key) {
                        lines.push(line(label, text, false));
                    }
                }
            }
        } else if e.af.pack == boris_check::PACK {
            lines.push(line(
                "source",
                "Boris check (boris check --format json)".into(),
                false,
            ));
        } else if let Some((_, rule)) = self.rules.rule(&f.code) {
            lines.push(line("source", rule.citation.source.clone(), false));
            lines.push(line("citation", rule.citation.url.clone(), true));
        }
        lines.extend(self.notes());
        ReadingModel {
            title: f.code.clone(),
            lines,
            breadcrumbs: vec![e.af.pack.clone(), f.code.clone()],
            markdown: None,
        }
    }

    fn inspector(&self, key: &str) -> InspectorModel {
        if key == CONTENT_AUDIT_RUN_KEY
            || key == CONTENT_AUDIT_REPORT_KEY
            || key == SOURCE_AUDIT_RUN_KEY
            || key == SOURCE_AUDIT_REPORT_KEY
        {
            let row = match key {
                CONTENT_AUDIT_RUN_KEY => self.control_row(),
                CONTENT_AUDIT_REPORT_KEY => self.report_row(),
                SOURCE_AUDIT_RUN_KEY => self.source_control_row(),
                _ => self.source_report_row(),
            };
            return InspectorModel {
                badges: row.badge.into_iter().collect(),
                fields: vec![
                    ("state".into(), row.title),
                    ("detail".into(), row.detail),
                    ("policy".into(), POLICY_PATH.into()),
                ],
                diagnostics: vec![],
                lists: vec![],
            };
        }
        let Some(e) = self.entry(key) else {
            return InspectorModel::default();
        };
        let f = &e.af.finding;
        let (set, rules) = self.hashes.map_or(("—".into(), "—".into()), |(a, r)| {
            (a.to_hex(), r.to_hex())
        });
        let mut evidence = Vec::new();
        if let Some(serde_json::Value::Object(m)) = &f.evidence.detail {
            for (k, v) in m {
                evidence.push(format!("{k}: {v}"));
            }
        }
        let publish = if e.blocks_publish() {
            Chip::new("blocks publishing", Tone::Error)
        } else {
            Chip::new("does not block publishing", Tone::Dim)
        };
        let authority = Chip::new(
            tier_label(f.tier),
            match f.tier {
                AuthorityTier::Heuristic => Tone::Dim,
                AuthorityTier::NormativeSpec | AuthorityTier::EngineDocumented => Tone::Normal,
            },
        );
        let mut fields = vec![
            ("code".into(), f.code.clone()),
            ("pack".into(), e.af.pack.clone()),
            ("subject".into(), f.subject.stable.0.clone()),
            ("target".into(), f.key.target_hash.to_hex()),
            ("status".into(), format!("{:?}", f.status).to_lowercase()),
            (
                "lifecycle".into(),
                if e.failed() {
                    lifecycle_label(e.state)
                } else {
                    "not checked"
                }
                .into(),
            ),
            ("artifacts".into(), set),
            ("ruleset".into(), rules),
            ("packs".into(), DEFAULT_PACKS.join(", ")),
            ("sidecar".into(), self.port.describe()),
        ];
        if e.af.pack == CONTENT_AUDIT_PACK
            && let Some(detail) = &f.evidence.detail
        {
            for (label, key) in [
                ("tool", "tool"),
                ("run", "run_id"),
                ("policy digest", "policy_digest"),
                ("scope", "scope"),
                ("lifecycle population", "population"),
                ("latest population", "latest_population"),
                ("staleness", "staleness"),
                ("delta basis", "delta_basis"),
                ("evidence", "evidence_path"),
                ("attribution", "attribution_detail"),
            ] {
                if let Some(text) = json_detail_text(detail, key) {
                    fields.push((label.into(), text));
                }
            }
        }
        InspectorModel {
            badges: vec![authority, publish],
            fields,
            diagnostics: e.diagnostic.clone().into_iter().collect(),
            lists: vec![("Evidence".into(), evidence)],
        }
    }
}

impl SnapshotLoadPort for AuditModule {
    fn load(&mut self, snap: &ProjectSnapshot) -> bool {
        self.page_paths = snap
            .pages
            .iter()
            .enumerate()
            .map(|(i, page)| (page.path.clone(), i))
            .collect();
        self.snap = snap.clone();
        false
    }
}

impl NounProjectionPort for AuditModule {
    fn noun(&self, key: &str) -> Option<NounId> {
        let entry = self.entry(key)?;
        let kind = if entry.diagnostic.is_some() {
            noun_kind::DIAGNOSTIC
        } else {
            noun_kind::FINDING
        };
        Some(NounId {
            account: AccountId("local".into()),
            kind: NounKind::register(kind),
            stable: StableId(key.into()),
        })
    }
}

impl SelectionInputPort for AuditModule {
    fn select(&mut self, key: Option<&str>) {
        self.selected = key.map(str::to_string);
    }
}

impl LinkAuditEvidencePort for AuditModule {
    fn merge_link_audit(&mut self, run_id: &str, findings: &[LinkAuditEvidence]) {
        self.merge_link_audit(run_id, findings);
    }
}

#[cfg(test)]
mod tests;
