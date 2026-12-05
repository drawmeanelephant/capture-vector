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

use crate::command::{CommandSpec, ContentAuditJob, Intent};
use crate::module::{
    Chip, InspectorModel, Link, Module, ModuleRegistration, ModuleSpec, NavItem, NavModel,
    OutputRecord, ProjectSnapshot, ReadingLine, ReadingModel, Registry, RowModel, Slot, Tone,
};
use crate::module::{
    CommandPort, ContentAuditEvidencePort, EventIngestPort, LinkAuditEvidencePort,
    NounProjectionPort, RailBadgePort, RowReferencePort, SelectionInputPort, SnapshotLoadPort,
};
use cv_core::events::engine::EngineEvent;
use cv_core::events::{AppEvent, Envelope};
use cv_core::id::{AccountId, NounId, NounKind, StableId, noun_kind};
use cv_core::rules::{
    ArtifactKind, AuthorityTier, CheckStatus, DedupKey, FindingLifecycle, Severity,
};
use cv_core::sys::Hash;
use cv_rules::{ArtifactSet, AuditFinding, Export, HtmlPage, IrGraph, Ruleset, boris_check};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

mod content_audit;

pub use content_audit::{
    CONTENT_AUDIT_AUTHORITY, CONTENT_AUDIT_PACK, ContentAuditCompleteRun, ContentAuditDeltaBasis,
    ContentAuditEvidence, ContentAuditFailedRun, ContentAuditStaleness,
};

pub const ID: &str = "audit";
pub const CONTENT_AUDIT_NAV: &str = "content-audit";
pub const CONTENT_AUDIT_RUN_KEY: &str = "content-audit:run";
pub const CONTENT_AUDIT_REPORT_KEY: &str = "content-audit:latest";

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
    fn describe(&self) -> String;
}

/// In-memory port: `files` by artifact path (root ignored); transitions
/// land in `records`.
#[derive(Default)]
pub struct MemoryPort {
    pub files: BTreeMap<String, Vec<u8>>,
    pub records: Vec<(DedupKey, FindingLifecycle)>,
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
    fn describe(&self) -> String {
        "in memory".into()
    }
}

mod policy;
pub use policy::{
    CANCEL_CONTENT_AUDIT, CONTENT_AUDIT_COLLECTIONS, ContentAuditControl, ContentAuditPolicyPort,
    ContentAuditToolState, EMPTY_STARTER_POLICY, LatestContentAudit, MemoryPolicyPort,
    OPEN_CONTENT_AUDIT_REPORT, POLICY_IMPORT, POLICY_PATH, POLICY_SETUP, PolicyCollectionHints,
    PolicyFileState, PolicyStatus, RUN_CONTENT_AUDIT, RUN_CONTENT_AUDIT_SCOPED, collection_hints,
    policy_explanation,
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

const MERGE_DRIVEN_PACKS: &[&str] = &[boris_check::PACK, LINK_AUDIT_PACK, CONTENT_AUDIT_PACK];

fn link_audit_finding(run_id: &str, f: &LinkAuditEvidence) -> AuditFinding {
    let subject = NounId {
        account: AccountId("local".into()),
        kind: NounKind::register(noun_kind::ARTIFACT),
        stable: StableId(format!("link-audit:{}", f.source)),
    };
    let target = format!("{}:{}:{}", f.source, f.line, f.target);
    let code = format!("link_audit_{}", f.kind);
    AuditFinding {
        pack: LINK_AUDIT_PACK.into(),
        finding: cv_core::rules::Finding {
            code: code.clone(),
            tier: AuthorityTier::Heuristic,
            severity: Severity::Error,
            status: CheckStatus::Failed,
            key: DedupKey {
                code,
                subject: subject.clone(),
                target_hash: cv_rules::sha256(target.as_bytes()),
            },
            subject,
            evidence: cv_core::rules::Evidence {
                summary: format!(
                    "Migration-lab link audit found {} in {} at line {}: {}. Heuristic/advisory evidence only; it cannot block publish.",
                    f.kind, f.source, f.line, f.reason
                ),
                detail: Some(serde_json::json!({
                    "run_id": run_id,
                    "source": f.source,
                    "target": f.target,
                    "line": f.line,
                    "kind": f.kind,
                    "reason": f.reason,
                    "authority": "heuristic advisory; never blocks preflight or publish",
                })),
            },
            fix: Some(cv_core::rules::FixIt {
                description: "Review the rendered local link or fragment in the built output."
                    .into(),
                replacement: None,
            }),
            lifecycle: FindingLifecycle::Open,
        },
    }
}

pub struct Entry {
    pub id: String,
    pub af: AuditFinding,
    pub state: FindingLifecycle,
}

impl Entry {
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
    running: Option<ContentAuditJob>,
    next_run_sequence: u64,
    rules: Ruleset,
    snap: ProjectSnapshot,
    entries: Vec<Entry>,
    views: BTreeMap<String, Vec<usize>>,
    /// Persisted non-default lifecycle by key id.
    overrides: BTreeMap<String, FindingLifecycle>,
    hashes: Option<(Hash, Hash)>,
    refresh: Option<Refresh>,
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
        let mut m = Self {
            port,
            policy,
            control,
            policy_status,
            running: None,
            next_run_sequence: 1,
            rules,
            snap: ProjectSnapshot::default(),
            entries: Vec::new(),
            views: BTreeMap::new(),
            overrides,
            hashes: None,
            refresh: None,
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
            next.push(Entry { id, af, state });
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

    /// Replace utility link-audit findings with the newest run's rows.
    /// They are constructed as Heuristic even at Error severity, so the
    /// authority boundary — never blocking — is structural rather than a
    /// severity convention.
    pub fn merge_link_audit(&mut self, run_id: &str, findings: &[LinkAuditEvidence]) {
        let (mut prev, mut next): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.af.pack == LINK_AUDIT_PACK);
        for f in findings {
            let af = link_audit_finding(run_id, f);
            let id = key_id(&af.finding.key);
            let state = match prev.iter().position(|e| e.id == id) {
                Some(i) if prev[i].state != FindingLifecycle::Fixed => prev.remove(i).state,
                Some(i) => {
                    prev.remove(i);
                    self.overrides
                        .get(&id)
                        .copied()
                        .unwrap_or(FindingLifecycle::Open)
                }
                None => self
                    .overrides
                    .get(&id)
                    .copied()
                    .unwrap_or(FindingLifecycle::Open),
            };
            next.push(Entry { id, af, state });
        }
        for mut e in prev {
            e.state = FindingLifecycle::Fixed;
            next.push(e);
        }
        sort_entries(&mut next);
        self.entries = next;
        self.reindex();
    }

    pub fn merge_content_audit(&mut self, evidence: ContentAuditEvidence) {
        let ContentAuditEvidence::Complete(run) = evidence else {
            return;
        };
        let projection = content_audit::project_content_audit(&run);
        let (previous_pack, mut next): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.af.pack == CONTENT_AUDIT_PACK);
        let mut previous_by_id: BTreeMap<String, Entry> = BTreeMap::new();
        for e in previous_pack {
            previous_by_id.entry(e.id.clone()).or_insert(e);
        }
        for mut af in projection.findings {
            let id = key_id(&af.finding.key);
            let state = match previous_by_id.remove(&id) {
                Some(prior) => {
                    preserve_content_audit_population(&mut af, &prior.af);
                    if prior.state != FindingLifecycle::Fixed {
                        prior.state
                    } else {
                        self.overrides
                            .get(&id)
                            .copied()
                            .unwrap_or(FindingLifecycle::Open)
                    }
                }
                None => self
                    .overrides
                    .get(&id)
                    .copied()
                    .unwrap_or(FindingLifecycle::Open),
            };
            next.push(Entry { id, af, state });
        }
        for (_, mut e) in previous_by_id {
            if !projection.zero_population
                && content_audit_population_key(&e.af) == Some(projection.population_key.as_str())
            {
                e.state = FindingLifecycle::Fixed;
            }
            next.push(e);
        }
        sort_entries(&mut next);
        self.entries = next;
        self.reindex();
    }

    /// Replace the Boris check findings with `report`'s; one that is gone
    /// from the newer report is fixed. `false` when `report` is not a
    /// check report (a usage error prints prose instead).
    fn merge_check(&mut self, report: &str) -> bool {
        let Ok(found) = boris_check::check_findings(report) else {
            return false;
        };
        let (mut prev, mut next): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.af.pack == boris_check::PACK);
        for af in found {
            let id = key_id(&af.finding.key);
            let state = match prev.iter().position(|e| e.id == id) {
                Some(i) if prev[i].state != FindingLifecycle::Fixed => prev.remove(i).state,
                Some(i) => {
                    prev.remove(i);
                    self.overrides
                        .get(&id)
                        .copied()
                        .unwrap_or(FindingLifecycle::Open)
                }
                None => self
                    .overrides
                    .get(&id)
                    .copied()
                    .unwrap_or(FindingLifecycle::Open),
            };
            next.push(Entry { id, af, state });
        }
        for mut e in prev {
            e.state = FindingLifecycle::Fixed;
            next.push(e);
        }
        sort_entries(&mut next);
        self.entries = next;
        self.reindex();
        true
    }

    fn reindex(&mut self) {
        let mut v: BTreeMap<String, Vec<usize>> = FIXED_VIEWS
            .iter()
            .map(|(k, _)| ((*k).to_string(), Vec::new()))
            .collect();
        for p in self.rules.packs() {
            v.insert(format!("pack:{}", p.meta.id), Vec::new());
        }
        for (i, e) in self.entries.iter().enumerate() {
            let f = &e.af.finding;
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

    fn control_row(&self) -> RowModel {
        let unavailable = self.run_unavailable();
        let running = self.running.as_ref();
        let (title, detail, chip, tone) = if let Some(job) = running {
            (
                format!("content audit {} is running", job.run_id),
                "cancel from the command palette; evidence is written under .cv/content-audit/"
                    .into(),
                Chip::new("running", Tone::Warn),
                Tone::Warn,
            )
        } else if let Some(why) = unavailable {
            (
                "content audit unavailable".into(),
                why,
                Chip::new("unavailable", Tone::Dim),
                Tone::Dim,
            )
        } else {
            (
                "run content audit".into(),
                format!(
                    "policy ready at {POLICY_PATH}; findings remain advisory and never block publish"
                ),
                Chip::new("ready", Tone::Ok),
                Tone::Normal,
            )
        };
        RowModel {
            key: CONTENT_AUDIT_RUN_KEY.into(),
            title,
            detail,
            badge: Some(chip),
            tone,
            rail: (tone != Tone::Normal).then_some(tone),
            path: false,
        }
    }

    fn report_row(&self) -> RowModel {
        let Some(latest) = &self.control.latest else {
            return RowModel {
                key: CONTENT_AUDIT_REPORT_KEY.into(),
                title: "no content-audit report".into(),
                detail: "complete a run; a missing or malformed report is never a clean pass"
                    .into(),
                badge: Some(Chip::new("empty", Tone::Dim)),
                tone: Tone::Dim,
                rail: None,
                path: false,
            };
        };
        let degraded = latest.report_state != "intact";
        RowModel {
            key: CONTENT_AUDIT_REPORT_KEY.into(),
            title: format!("latest · {}", latest.run_id),
            detail: if latest.detail.is_empty() {
                format!("{} · {}", latest.terminal, latest.report_state)
            } else {
                latest.detail.clone()
            },
            badge: Some(Chip::new(
                latest.report_state.clone(),
                if degraded { Tone::Warn } else { Tone::Ok },
            )),
            tone: if degraded { Tone::Warn } else { Tone::Normal },
            rail: degraded.then_some(Tone::Warn),
            path: false,
        }
    }

    fn control_reading(&self) -> ReadingModel {
        let mut lines = Vec::new();
        let line = |label: &str, text: String| ReadingLine {
            label: Some(label.into()),
            text,
            tone: Tone::Normal,
            mono: false,
        };
        match &self.control.tool {
            ContentAuditToolState::NoWorkspace => {
                lines.push(line("tool", "not located: no workspace is open".into()))
            }
            ContentAuditToolState::Ready { source } => lines.push(line(
                "tool",
                format!("boris-content-audit/0.2.0 ready through {source}"),
            )),
            ContentAuditToolState::Absent { reason } => lines.push(line("tool", reason.clone())),
            ContentAuditToolState::Mismatch { found, want } => {
                lines.push(line("tool", format!("found {found}; pinned {want}")))
            }
            ContentAuditToolState::Failed { reason } => lines.push(line("tool", reason.clone())),
        }
        lines.push(line(
            "policy",
            format!("{} · {:?}", POLICY_PATH, self.policy_status.state),
        ));
        if let Some(job) = &self.running {
            lines.push(line(
                "running",
                format!(
                    "{} · {} collection filter(s)",
                    job.run_id,
                    job.collections.len()
                ),
            ));
        }
        lines.push(ReadingLine {
            label: Some("authority".into()),
            text: CONTENT_AUDIT_AUTHORITY.into(),
            tone: Tone::Dim,
            mono: false,
        });
        ReadingModel {
            title: "Content audit".into(),
            lines,
            breadcrumbs: vec!["Audit".into(), "Content audit".into()],
            markdown: None,
        }
    }

    fn report_reading(&self) -> ReadingModel {
        let line = |label: &str, text: String| ReadingLine {
            label: Some(label.into()),
            text,
            tone: Tone::Normal,
            mono: false,
        };
        let Some(latest) = &self.control.latest else {
            return ReadingModel {
                title: "No content-audit report".into(),
                lines: vec![line(
                    "state",
                    "No completed report is known. A zero-population or missing report is not evidence of clean content.".into(),
                )],
                breadcrumbs: vec!["Audit".into(), "Content audit".into()],
                markdown: None,
            };
        };
        let mut lines = vec![
            line("run", latest.run_id.clone()),
            line("terminal", latest.terminal.clone()),
            line("report state", latest.report_state.clone()),
        ];
        if !latest.detail.is_empty() {
            lines.push(line("detail", latest.detail.clone()));
        }
        for (label, value) in [
            (
                "page family",
                Some(latest.page_family.clone()).filter(|v| !v.is_empty()),
            ),
            (
                "collections",
                (!latest.collections.is_empty()).then(|| latest.collections.join(", ")),
            ),
            ("policy digest", latest.policy_digest.clone()),
            ("scope", latest.scope.clone()),
            ("records", latest.records.map(|n| n.to_string())),
            ("exceptions", latest.exceptions.map(|n| n.to_string())),
            (
                "missing coverage",
                latest.missing_coverage.map(|n| n.to_string()),
            ),
            (
                "malformed records",
                latest.malformed_records.map(|n| n.to_string()),
            ),
            ("delta basis", latest.delta_basis.clone()),
            ("report", latest.report_path.clone()),
            ("stderr", latest.stderr_path.clone()),
            ("evidence", latest.evidence_path.clone()),
        ] {
            if let Some(value) = value {
                lines.push(line(label, value));
            }
        }
        if let Some(error) = &self.control.scan_error {
            lines.push(ReadingLine {
                label: Some("scan".into()),
                text: error.clone(),
                tone: Tone::Warn,
                mono: false,
            });
        }
        ReadingModel {
            title: format!("Content audit {}", latest.run_id),
            lines,
            breadcrumbs: vec!["Audit".into(), "Content audit".into()],
            markdown: None,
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
        let count = |k: &str| Some(self.view(Some(k)).len() as u64);
        let mut items: Vec<NavItem> = FIXED_VIEWS
            .iter()
            .map(|(k, l)| NavItem {
                key: (*k).into(),
                label: (*l).into(),
                count: count(k),
            })
            .collect();
        items.insert(
            1,
            NavItem {
                key: CONTENT_AUDIT_NAV.into(),
                label: "Content audit".into(),
                count: Some(2),
            },
        );
        for (prefix, label) in [("pack:", "Pack"), ("rule:", "Rule"), ("noun:", "Page")] {
            for k in self.views.keys().filter(|k| k.starts_with(prefix)) {
                items.push(NavItem {
                    key: k.clone(),
                    label: format!("{label} · {}", &k[prefix.len()..]),
                    count: count(k),
                });
            }
        }
        NavModel { items }
    }

    fn list_len(&self, nav: Option<&str>) -> usize {
        if nav == Some(CONTENT_AUDIT_NAV) {
            return 2;
        }
        self.view(nav).len()
    }

    fn row(&self, nav: Option<&str>, i: usize) -> RowModel {
        if nav == Some(CONTENT_AUDIT_NAV) {
            return match i {
                0 => self.control_row(),
                1 => self.report_row(),
                _ => RowModel::default(),
            };
        }
        let Some(e) = self.view(nav).get(i).map(|&j| &self.entries[j]) else {
            return RowModel::default();
        };
        let f = &e.af.finding;
        let failed = e.failed();
        let severity = match f.severity() {
            Severity::Error => Tone::Error,
            Severity::Warning => Tone::Warn,
            Severity::Info => Tone::Normal,
        };
        RowModel {
            key: e.id.clone(),
            title: format!("{} · {}", f.code, f.subject.stable.0),
            detail: f.evidence.summary.clone(),
            badge: Some(if failed {
                Chip::new(
                    lifecycle_label(e.state),
                    match e.state {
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
                _ => None,
            };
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
        if key == CONTENT_AUDIT_RUN_KEY || key == CONTENT_AUDIT_REPORT_KEY {
            let row = if key == CONTENT_AUDIT_RUN_KEY {
                self.control_row()
            } else {
                self.report_row()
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
            diagnostics: vec![],
            lists: vec![("Evidence".into(), evidence)],
        }
    }
}

impl EventIngestPort for AuditModule {
    fn ingest(&mut self, env: &Envelope) -> bool {
        match &env.payload {
            AppEvent::Engine(EngineEvent::BuildFinished { .. }) => {
                self.evaluate();
                true
            }
            AppEvent::Engine(EngineEvent::BuildFailed { .. }) => {
                let was = self.stale;
                self.stale = self.hashes.is_some();
                was != self.stale
            }
            AppEvent::Engine(EngineEvent::VerbReported(r)) if r.verb == "check" => {
                self.merge_check(&r.stderr)
            }
            _ => false,
        }
    }
}

impl SnapshotLoadPort for AuditModule {
    fn load(&mut self, snap: &ProjectSnapshot) -> bool {
        self.snap = snap.clone();
        false
    }
}

impl NounProjectionPort for AuditModule {
    fn noun(&self, key: &str) -> Option<NounId> {
        self.entry(key)?;
        Some(NounId {
            account: AccountId("local".into()),
            kind: NounKind::register(noun_kind::FINDING),
            stable: StableId(key.into()),
        })
    }
}

impl SelectionInputPort for AuditModule {
    fn select(&mut self, key: Option<&str>) {
        self.selected = key.map(str::to_string);
    }
}

impl CommandPort for AuditModule {
    fn commands(&self) -> Vec<CommandSpec> {
        let no_selection = || {
            self.selected
                .as_deref()
                .and_then(|key| self.entry(key))
                .is_none()
                .then(|| "select a finding first".to_string())
        };
        let run_why = self.run_unavailable();
        let report_why = match self
            .control
            .latest
            .as_ref()
            .and_then(|latest| latest.report_path.as_ref())
        {
            Some(_) => None,
            None if self.control.latest.is_some() => {
                Some("the latest content audit produced no complete report.v2.json".into())
            }
            None => Some("complete a content audit first".into()),
        };
        vec![
            CommandSpec::new(POLICY_SETUP, "Set up content-audit policy…"),
            CommandSpec::new(RUN_CONTENT_AUDIT, "Run content audit").disabled(run_why.clone()),
            CommandSpec::new(
                RUN_CONTENT_AUDIT_SCOPED,
                "Run content audit with collections…",
            )
            .disabled(run_why),
            CommandSpec::new(CANCEL_CONTENT_AUDIT, "Cancel content audit")
                .disabled((self.running.is_none()).then(|| "no content audit is running".into())),
            CommandSpec::new(
                OPEN_CONTENT_AUDIT_REPORT,
                "Open latest content-audit report",
            )
            .disabled(report_why),
            CommandSpec::new("audit.snooze", "Snooze finding (ignore)").disabled(no_selection()),
            CommandSpec::new("audit.wontfix", "Mark finding won't fix").disabled(no_selection()),
            CommandSpec::new("audit.reopen", "Reopen finding").disabled(no_selection()),
        ]
    }

    fn run(&mut self, command: &str) -> Vec<Intent> {
        match command {
            POLICY_SETUP => self.policy_setup(),
            RUN_CONTENT_AUDIT => self.start_content_audit(Vec::new()),
            RUN_CONTENT_AUDIT_SCOPED => self.scoped_dialog(),
            CANCEL_CONTENT_AUDIT => self.cancel_content_audit(),
            OPEN_CONTENT_AUDIT_REPORT => self.open_latest_report(),
            "audit.snooze" => self.transition(FindingLifecycle::Ignored),
            "audit.wontfix" => self.transition(FindingLifecycle::Wontfix),
            "audit.reopen" => self.transition(FindingLifecycle::Open),
            _ => Vec::new(),
        }
    }
}

impl LinkAuditEvidencePort for AuditModule {
    fn merge_link_audit(&mut self, run_id: &str, findings: &[LinkAuditEvidence]) {
        self.merge_link_audit(run_id, findings);
    }
}

impl ContentAuditEvidencePort for AuditModule {
    fn merge_content_audit(&mut self, evidence: ContentAuditEvidence) {
        if let ContentAuditEvidence::Complete(run) = &evidence {
            self.control.latest = Some(latest_from_complete_run(run));
        }
        self.running = None;
        self.merge_content_audit(evidence);
    }

    fn content_audit_started(&mut self, _requested: &str, job: &ContentAuditJob) {
        self.running = Some(job.clone());
    }

    fn content_audit_finished(
        &mut self,
        job: &ContentAuditJob,
        summary: &cv_core::events::shell::ContentAuditRunSummary,
    ) {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.operation == job.operation)
        {
            self.running = None;
        }
        self.control.latest = Some(latest_from_summary(summary));
    }
}

fn latest_from_complete_run(run: &ContentAuditCompleteRun) -> LatestContentAudit {
    let report = &run.report;
    LatestContentAudit {
        run_id: run.run_id.clone(),
        lifecycle: "finished".into(),
        report_state: "intact".into(),
        terminal: "completed".into(),
        detail: format!(
            "{} source record(s), {} poetry record(s), {} exception(s)",
            report.totals.source_records,
            report.totals.poetry_records,
            report.exceptions.len()
        ),
        evidence_path: run.evidence_path.as_ref().map(|path| {
            path.strip_suffix("out/report.v2.json")
                .unwrap_or(path)
                .trim_end_matches('/')
                .to_string()
        }),
        report_path: run.evidence_path.clone(),
        stderr_path: None,
        page_family: report.page_family.as_str().into(),
        collections: report.collection_filter.clone(),
        policy_digest: Some(report.policy_digest.clone()),
        scope: Some(format!(
            "{} · {}",
            report.scope.type_name.as_str(),
            report.scope.totals.as_str()
        )),
        records: Some(report.totals.records_discovered),
        exceptions: Some(report.exceptions.len() as u64),
        missing_coverage: Some(report.missing_coverage.len() as u64),
        malformed_records: Some(report.totals.malformed_records),
        delta_basis: run.delta_basis.previous_report_path.clone(),
    }
}

fn latest_from_summary(
    summary: &cv_core::events::shell::ContentAuditRunSummary,
) -> LatestContentAudit {
    LatestContentAudit {
        run_id: summary.run_id.clone(),
        lifecycle: "finished".into(),
        report_state: if summary.report_path.is_some() {
            "intact".into()
        } else {
            "not completion evidence".into()
        },
        terminal: format!("{:?}", summary.terminal),
        detail: summary.detail.clone(),
        evidence_path: summary.evidence_path.clone(),
        report_path: summary.report_path.clone(),
        stderr_path: summary.stderr_path.clone(),
        page_family: String::new(),
        collections: Vec::new(),
        policy_digest: None,
        scope: None,
        records: None,
        exceptions: None,
        missing_coverage: None,
        malformed_records: None,
        delta_basis: None,
    }
}

impl RowReferencePort for AuditModule {
    fn contains(&self, key: &str) -> bool {
        key == CONTENT_AUDIT_RUN_KEY || key == CONTENT_AUDIT_REPORT_KEY || self.entry(key).is_some()
    }

    fn link(&self, key: &str) -> Option<Link> {
        let entry = self.entry(key)?;
        let finding = &entry.af.finding;
        let s = &finding.subject.stable.0;
        if entry.af.pack == CONTENT_AUDIT_PACK {
            if finding.subject.kind != NounKind::register(noun_kind::PAGE) {
                return None;
            }
            let mut matches = self
                .snap
                .pages
                .iter()
                .filter(|p| p.explicit_id && p.id == *s);
            let page = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            return Some(Link {
                module: super::pages::ID,
                key: page.path.clone(),
                label: "Open source page".into(),
            });
        }
        let page = self
            .snap
            .pages
            .iter()
            .find(|p| p.id == *s || p.output.as_deref() == Some(s.as_str()))?;
        Some(Link {
            module: super::pages::ID,
            key: page.path.clone(),
            label: "Open source page".into(),
        })
    }

    fn source(&self, _key: &str) -> Option<String> {
        None
    }
}

impl RailBadgePort for AuditModule {
    fn badge(&self) -> Option<u64> {
        self.hashes.map(|_| self.open_count() as u64)
    }
}

#[cfg(test)]
mod tests;
