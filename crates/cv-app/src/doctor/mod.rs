//! Fills the Doctor's [`Feed`]: the engine lookup and probe (from
//! `cv-engine`'s typed results), the `.cv/` sidecar state (read-only
//! stamp reads), and this build's identity. The Doctor module renders it.

pub mod scene;

use crate::build_info;
use cv_core::engine::{BORIS_PIN, EngineSource};
use cv_engine::EngineError;
use cv_engine::content_audit as audit_tool;
use cv_engine::lab::PINNED as LAB_PINNED;
use cv_engine::locate::{EngineIdentity, Locator};
use cv_engine::oliver::{self, OliverError};
use cv_engine::probe::{CapabilityReport, WatchMode};
use cv_model::modules::doctor::{
    self, AppBuild, ContentAuditHealth, ContentAuditLatestRun, ContentAuditReportState,
    ContentAuditRunLifecycle, ContentAuditState, EngineState, Feed, ImportsHealth, Located, Lock,
    LockHolder, Namespace, Pin, Probe, Stamp, Store,
};
use cv_model::modules::research::OliverState;
use cv_store::content_audit as audit_evidence;
use cv_store::imports::{self as imports_store, ReviewLog};
use cv_store::sidecar;
use std::fs::OpenOptions;
use std::path::Path;

pub fn pin() -> Pin {
    Pin {
        version: BORIS_PIN.version.into(),
        vcs_revision: BORIS_PIN.vcs_revision.into(),
    }
}

pub fn lab_pin() -> Pin {
    Pin {
        version: LAB_PINNED.tool_id.into(),
        vcs_revision: LAB_PINNED.commit.into(),
    }
}

pub fn content_audit_pin() -> Pin {
    Pin {
        version: audit_tool::PINNED.tool_id.into(),
        vcs_revision: audit_tool::PINNED.commit.into(),
    }
}

pub fn oliver_pin() -> Pin {
    Pin {
        version: oliver::OLIVER_VERSION.into(),
        vcs_revision: oliver::OLIVER_VCS_REVISION.into(),
    }
}

/// The content-audit gate plus the ordered search space it tried, for Doctor.
pub struct ContentAuditLocation {
    pub state: ContentAuditState,
    pub candidates: Vec<(EngineSource, String)>,
}

fn audit_source_label(source: &EngineSource) -> String {
    doctor::content_audit_source_label(source).into()
}

fn audit_state_error(e: audit_tool::AuditError) -> ContentAuditState {
    match e {
        audit_tool::AuditError::NotFound { searched } => ContentAuditState::Absent {
            searched: searched.iter().map(|p| p.display().to_string()).collect(),
        },
        audit_tool::AuditError::OverrideMissing(path) => ContentAuditState::OverrideMissing {
            path: path.display().to_string(),
        },
        audit_tool::AuditError::VersionMismatch {
            path,
            source_kind,
            found,
            expected,
        } => ContentAuditState::Mismatch {
            found,
            want: expected.into(),
            path: path.display().to_string(),
            source: audit_source_label(&source_kind),
        },
        other => ContentAuditState::Failed {
            error: other.to_string(),
        },
    }
}

/// Locate and gate the pinned content-audit binary. `None` uses the
/// production search order; tests inject a locator instead of changing
/// process-wide environment.
pub fn locate_content_audit_detailed(
    root: &Path,
    locator: Option<&cv_engine::locate::Locator>,
) -> ContentAuditLocation {
    let owned;
    let loc = match locator {
        Some(l) => l,
        None => {
            owned = audit_tool::locator_from_env(root);
            &owned
        }
    };
    let candidates = audit_tool::candidates(loc)
        .into_iter()
        .map(|(source, path)| (source, path.display().to_string()))
        .collect();
    let state = match audit_tool::locate(loc, root, audit_tool::PINNED) {
        Ok(id) => ContentAuditState::Located {
            tool_id: id.tool_id,
            source: audit_source_label(&id.source),
            path: id.path.display().to_string(),
            build_info_raw: id.build_info_raw,
        },
        Err(e) => audit_state_error(e),
    };
    ContentAuditLocation { state, candidates }
}

/// The Oliver renderer locate/gate plus the ordered search space it tried.
/// The typed outcome is retained so the workspace installs exactly the
/// renderer Doctor describes; it is never located twice with different facts.
pub struct OliverLocation {
    pub state: OliverState,
    pub candidates: Vec<(EngineSource, String)>,
    pub outcome: Result<oliver::Oliver, OliverError>,
}

fn oliver_source_label(source: &EngineSource) -> String {
    match source {
        EngineSource::EnvOverride => "CV_OLIVER_BIN",
        EngineSource::Bundled => "bundled",
        EngineSource::Path => "PATH",
        EngineSource::SiblingCheckout => "sibling checkout",
    }
    .into()
}

fn oliver_source_for(path: &Path, candidates: &[(EngineSource, String)]) -> String {
    let path = path.display().to_string();
    candidates
        .iter()
        .find(|(_, candidate)| *candidate == path)
        .map(|(source, _)| oliver_source_label(source))
        .unwrap_or_else(|| "located candidate".into())
}

fn oliver_state_error(e: &OliverError, candidates: &[(EngineSource, String)]) -> OliverState {
    match e {
        OliverError::NotFound { .. } => OliverState::Absent {
            searched: candidates.iter().map(|(_, p)| p.clone()).collect(),
        },
        OliverError::OverrideMissing(path) => OliverState::OverrideMissing {
            path: path.display().to_string(),
        },
        OliverError::VersionMismatch {
            path,
            found,
            expected,
        } => OliverState::Mismatch {
            found: found.clone(),
            want: expected.clone(),
            path: path.display().to_string(),
            source: oliver_source_for(path, candidates),
        },
        OliverError::VersionInvalid { path, raw } => OliverState::Invalid {
            path: path.display().to_string(),
            raw: raw.clone(),
            source: oliver_source_for(path, candidates),
        },
        other => OliverState::Failed {
            error: other.to_string(),
        },
    }
}

/// Locate and gate the pinned Oliver binary. `None` uses the production
/// search order; tests inject a locator instead of changing process-wide env.
pub fn locate_oliver_detailed(root: &Path, locator: Option<&Locator>) -> OliverLocation {
    let owned;
    let loc = match locator {
        Some(l) => l,
        None => {
            owned = oliver::locator(root);
            &owned
        }
    };
    let candidates: Vec<_> = oliver::candidates(loc)
        .into_iter()
        .map(|(source, path)| (source, path.display().to_string()))
        .collect();
    let outcome = oliver::locate_with(loc, root);
    let state = match &outcome {
        Ok(o) => {
            let id = o.identity();
            OliverState::Located {
                version_line: id.version_line.clone(),
                source: oliver_source_label(&id.source),
                path: id.path.display().to_string(),
            }
        }
        Err(e) => oliver_state_error(e, &candidates),
    };
    OliverLocation {
        state,
        candidates,
        outcome,
    }
}

pub fn app_build() -> AppBuild {
    AppBuild {
        version: build_info::version_line(),
        vcs_revision: build_info::VCS_REVISION.into(),
        target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
        .into(),
        toolchain: build_info::toolchain().into(),
        logging: crate::logging::describe(),
    }
}

fn home() -> Option<String> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .map(|h| h.to_string_lossy().into_owned())
        .filter(|h| h.len() > 1)
}

/// A fresh feed for a window with `root` open (or none), installed so
/// the next registry's Doctor reads it. With the namespace open outcomes
/// available, the feed carries a read-only probe that disclosure moments
/// use to refresh sidecar health from disk.
pub fn install(root: Option<&Path>, opened: Option<&StoreOpen>) -> Feed {
    let feed = feed_for(root, opened);
    doctor::install(feed.clone());
    feed
}

/// The feed [`install`] registers, built without the thread-local install
/// so an open worker can prepare it off the UI thread. The effect that
/// publishes the workspace installs it there.
pub fn feed_for(root: Option<&Path>, opened: Option<&StoreOpen>) -> Feed {
    let feed = match (root, opened) {
        (Some(root), Some(opened)) => {
            let root = root.to_path_buf();
            let opened = opened.clone();
            Feed::with_store_probe(move || store(&root, &opened))
        }
        _ => Feed::default(),
    };
    feed.update(|f| {
        f.pin = pin();
        f.lab.pin = lab_pin();
        f.content_audit.pin = content_audit_pin();
        f.oliver.pin = oliver_pin();
        f.content_audit.grammar_pin = audit_tool::PINNED.boris_grammar_pin.into();
        f.content_audit.platforms = "macOS and Linux only at the pin; Windows unsupported".into();
        f.app = app_build();
        if let Some(r) = root {
            let r = r.display().to_string();
            f.store.root = Some(r.clone());
            f.redact.push((r, "<workspace>".into()));
        }
        f.redact.extend(home().map(|h| (h, "~".into())));
    });
    feed
}

/// Refresh the installed workspace feed after a composition-root mutation
/// of `.cv` evidence. Feeds without a workspace probe (fixture scenes and
/// tests) treat this as a no-op.
pub fn refresh_installed_store() {
    doctor::installed().refresh_store();
}

pub fn candidates(l: &Locator) -> Vec<(EngineSource, String)> {
    l.candidates()
        .into_iter()
        .map(|(s, p)| (s, p.display().to_string()))
        .collect()
}

pub fn located(id: &EngineIdentity) -> EngineState {
    EngineState::Located(Located {
        source: id.source.clone(),
        path: id.path.display().to_string(),
        version: id.version.clone(),
        vcs_revision: id.vcs_revision.clone(),
        build_info_raw: id.build_info_raw.clone(),
    })
}

pub fn probe(r: &CapabilityReport) -> Probe {
    Probe {
        os: r.os.clone(),
        caps: r.caps,
        native_watch: r.watch_mode == WatchMode::Native,
        evidence: r.evidence.clone(),
    }
}

/// Why the gate refused, as Doctor shows it.
pub fn engine_state(e: &EngineError) -> EngineState {
    match e {
        EngineError::NotFound { .. } => EngineState::NotFound,
        EngineError::OverrideMissing(p) => EngineState::OverrideMissing {
            path: p.display().to_string(),
        },
        EngineError::VersionMismatch {
            path,
            source_kind,
            found,
            found_vcs,
            ..
        } => EngineState::VersionMismatch {
            source: source_kind.clone(),
            path: path.display().to_string(),
            found: found.clone(),
            found_vcs: found_vcs.clone(),
        },
        EngineError::BuildInfoInvalid { path, raw } => EngineState::BuildInfoInvalid {
            path: path.display().to_string(),
            raw: raw.clone(),
        },
        other => EngineState::Failed {
            error: other.to_string(),
        },
    }
}

/// How this window's open of one namespace went.
#[derive(Debug, Clone, Default)]
pub struct Opened {
    pub lock: Option<LockHolder>,
    pub error: Option<String>,
}

/// Per-namespace opens from `open_workspace`.
#[derive(Debug, Clone, Default)]
pub struct StoreOpen {
    pub research: Opened,
    pub audit: Opened,
    pub ledger: Opened,
    /// Imports is read-only here; there is no session-long open outcome.
    pub imports: Opened,
    /// Content-audit evidence is read-only here; run locks are per run, not
    /// a namespace writer lock held by a window.
    pub content_audit: Opened,
    /// The `cv_core::store::Store` sidecar (`.cv/store/`).
    pub journal: Opened,
}

fn stamp(root: &Path, ns: &sidecar::Namespace) -> Stamp {
    match sidecar::read_version(root, ns) {
        Ok(None) => Stamp::Absent,
        Ok(Some(0)) => Stamp::Unstamped,
        Ok(Some(v)) => Stamp::Version(v),
        Err(e) => Stamp::Unreadable(e.to_string()),
    }
}

/// The holder of an existing lock file. Opens already know their own
/// outcome; for a read-only namespace (ledger) probe without creating or
/// deleting the stable lock file. A successful probe is released at once.
fn lock_state(root: &Path, rel: &str, known: Option<LockHolder>) -> Option<LockHolder> {
    let path = cv_store::paths::confined_file(root, Path::new(rel)).ok()?;
    if !path.is_file() {
        return None;
    }
    if let Some(h) = known {
        return Some(h);
    }
    let file = OpenOptions::new().read(true).write(true).open(&path).ok()?;
    let state = match file.try_lock() {
        Ok(()) => LockHolder::NotHeld,
        Err(std::fs::TryLockError::WouldBlock) => LockHolder::OtherProcess,
        Err(std::fs::TryLockError::Error(_)) => LockHolder::Unknown,
    };
    drop(file);
    Some(state)
}

/// Inspect `.cv/imports/` without creating anything or taking run locks.
/// A missing directory is a healthy empty state; malformed evidence is
/// counted rather than repaired.
fn imports_health(root: &Path) -> ImportsHealth {
    let mut out = ImportsHealth::default();
    match imports_store::scan(root) {
        Ok(runs) => {
            out.runs = Some(runs.len() as u64);
            out.unreadable_runs = runs.iter().filter(|r| r.record.is_err()).count() as u64;
        }
        Err(e) => out.scan_error = Some(e.to_string()),
    }
    match ReviewLog::open(root) {
        Ok((_, _, scan)) => {
            out.review_lines = scan.lines;
            out.undecodable_review_lines = scan.undecodable;
            out.unsupported_review_lines = scan.unsupported;
            out.torn_review_bytes = scan.torn_bytes;
        }
        Err(e) => out.review_error = Some(e.to_string()),
    }
    out
}

fn audit_lifecycle(l: audit_evidence::Lifecycle) -> ContentAuditRunLifecycle {
    match l {
        audit_evidence::Lifecycle::Running => ContentAuditRunLifecycle::Running,
        audit_evidence::Lifecycle::Interrupted => ContentAuditRunLifecycle::Interrupted,
        audit_evidence::Lifecycle::Refused => ContentAuditRunLifecycle::Refused,
        audit_evidence::Lifecycle::Finished => ContentAuditRunLifecycle::Finished,
        audit_evidence::Lifecycle::Unknown => ContentAuditRunLifecycle::Unknown,
    }
}

fn audit_report_state(s: audit_evidence::ReportState) -> ContentAuditReportState {
    match s {
        audit_evidence::ReportState::NotApplicable => ContentAuditReportState::NotApplicable,
        audit_evidence::ReportState::NotCompletionEvidence => {
            ContentAuditReportState::NotCompletionEvidence
        }
        audit_evidence::ReportState::Intact => ContentAuditReportState::Intact,
        audit_evidence::ReportState::Superseded => ContentAuditReportState::Superseded,
        audit_evidence::ReportState::Partial => ContentAuditReportState::Partial,
        audit_evidence::ReportState::Corrupt => ContentAuditReportState::Corrupt,
        audit_evidence::ReportState::Missing => ContentAuditReportState::Missing,
        audit_evidence::ReportState::Oversized => ContentAuditReportState::Oversized,
    }
}

fn audit_exit(e: cv_store::content_audit::ExitClassification, code: Option<i32>) -> String {
    let label = match e {
        cv_store::content_audit::ExitClassification::Completed => "completed",
        cv_store::content_audit::ExitClassification::CompletedNoSelectedFindings => {
            "completed without selected findings"
        }
        cv_store::content_audit::ExitClassification::CompletedWithSelectedFindings => {
            "completed with selected findings"
        }
        cv_store::content_audit::ExitClassification::UsageError => "usage error",
        cv_store::content_audit::ExitClassification::IoOrOwnershipError => "I/O or ownership error",
        cv_store::content_audit::ExitClassification::ContractInputError => "contract input error",
        cv_store::content_audit::ExitClassification::SystemFailure => "system failure",
        cv_store::content_audit::ExitClassification::Cancelled => "cancelled",
    };
    match code {
        Some(code) => format!("{label} (exit {code})"),
        None => label.into(),
    }
}

/// Inspect `.cv/content-audit/` without creating anything or taking run
/// locks. Only run ids, lifecycle/report classes, counts, durations and
/// relative artifact spellings cross into the model: host absolute source,
/// tool, policy and previous-report paths remain in `.cv` evidence.
fn content_audit_health(root: &Path) -> ContentAuditHealth {
    let policy = audit_evidence::RetentionPolicy::default();
    let mut out = ContentAuditHealth {
        retention_max_runs: policy.max_runs as u64,
        retention_max_report_bytes: policy.max_report_bytes,
        retention_max_run_report_bytes: policy.max_run_report_bytes,
        retention_max_entries: audit_evidence::REPORT_TREE_ENTRIES_CAP,
        ..ContentAuditHealth::default()
    };
    let items = match audit_evidence::inspect(root) {
        Ok(items) => items,
        Err(e) => {
            out.scan_error = Some(e.to_string());
            return out;
        }
    };
    out.runs = Some(items.len() as u64);
    for item in &items {
        if item.run.record.is_err() {
            out.unreadable_runs += 1;
        }
        match audit_lifecycle(item.lifecycle) {
            ContentAuditRunLifecycle::Running => out.running += 1,
            ContentAuditRunLifecycle::Interrupted => out.interrupted += 1,
            ContentAuditRunLifecycle::Refused => out.refused += 1,
            ContentAuditRunLifecycle::Finished => out.finished += 1,
            ContentAuditRunLifecycle::Unknown => out.unknown_lifecycle += 1,
        }
        match audit_report_state(item.report.state) {
            ContentAuditReportState::NotApplicable => out.not_applicable += 1,
            ContentAuditReportState::NotCompletionEvidence => out.not_completion += 1,
            ContentAuditReportState::Intact => out.intact += 1,
            ContentAuditReportState::Superseded => out.superseded += 1,
            ContentAuditReportState::Partial => out.partial += 1,
            ContentAuditReportState::Corrupt => out.corrupt += 1,
            ContentAuditReportState::Missing => out.missing += 1,
            ContentAuditReportState::Oversized => out.oversized += 1,
        }
        if item
            .run
            .record
            .as_ref()
            .is_ok_and(|rec| rec.mode == "generic")
        {
            out.generic_runs += 1;
            if item.report.state == audit_evidence::ReportState::Intact {
                out.generic_intact += 1;
            }
        }
        out.report_bytes = out.report_bytes.saturating_add(item.report.bytes);
        out.report_entries = out.report_entries.saturating_add(item.report.entries);
    }
    out.latest = items
        .iter()
        .filter_map(|item| item.run.record.as_ref().ok().map(|record| (item, record)))
        .max_by_key(|(item, record)| (record.started_ms, item.run.id.as_str()))
        .map(|(item, record)| ContentAuditLatestRun {
            run_id: item.run.id.clone(),
            lifecycle: audit_lifecycle(item.lifecycle),
            report_state: audit_report_state(item.report.state),
            exit: record
                .finished
                .as_ref()
                .map(|f| audit_exit(f.exit, f.exit_code)),
            duration_ms: record.finished.as_ref().map(|f| f.duration_ms),
            missing: item.report.missing.iter().take(5).cloned().collect(),
            problems: item.report.problems.iter().take(5).cloned().collect(),
        });
    if let Some((_, record)) = items
        .iter()
        .filter_map(|item| item.run.record.as_ref().ok().map(|record| (item, record)))
        .filter(|(item, record)| {
            record.mode == "generic" && item.report.state == audit_evidence::ReportState::Intact
        })
        .max_by_key(|(item, record)| (record.started_ms, item.run.id.as_str()))
    {
        let findings = root
            .join(audit_evidence::DIR)
            .join(&record.run_id)
            .join(audit_evidence::OUT)
            .join("findings.v1.json");
        if let Ok(bytes) = std::fs::read(findings)
            && let Ok(decoded) = cv_contracts::source_audit::FindingsV1::decode(&bytes)
        {
            out.upstream_rule_pack_id = Some(decoded.rule_pack.pack_id.clone());
            out.upstream_rule_pack_version = decoded.rule_pack.pack_version.clone();
            out.upstream_rule_pack_digest = Some(decoded.rule_pack.digest.as_str().into());
        }
    }
    let pack_rel = std::path::Path::new(cv_model::modules::audit::RULE_PACK_PATH);
    match cv_store::paths::confined(root, pack_rel).and_then(|path| {
        let meta = std::fs::symlink_metadata(&path)?;
        if cv_store::paths::is_link(&meta) || !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "not a regular non-link file",
            ));
        }
        std::fs::read(&path).map(|bytes| (path, meta.len(), bytes))
    }) {
        Ok((path, len, bytes)) => {
            out.rule_pack_state = Some("present".into());
            out.rule_pack_path = Some(path.display().to_string());
            out.rule_pack_bytes = Some(len);
            out.rule_pack_sha256 = Some(audit_evidence::sha256_hex(&bytes));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            out.rule_pack_state = Some("absent".into());
        }
        Err(e) => {
            out.rule_pack_state = Some(format!("unusable: {e}"));
        }
    }
    out
}

/// Read every namespace's stamp (never writing), with what the opens
/// reported. Runs on the open path, never inside a frame.
pub fn store(root: &Path, opened: &StoreOpen) -> Store {
    let research_index = cv_store::paths::project_index_dir(root, "research")
        .ok()
        .map(|d| d.join(cv_notes::disk::INDEX).display().to_string());
    let audit_lock = format!(
        "{}/{}",
        cv_store::audit::DIR,
        Path::new(cv_store::audit::LIFECYCLE)
            .with_extension("lock")
            .display()
    );
    let ledger_index = cv_ledger::LedgerIndex::path_for(root)
        .ok()
        .map(|p| p.display().to_string());
    let journal_index = cv_store::docs::index_path(root)
        .ok()
        .map(|p| p.display().to_string());
    let observed_lock = |path: String, known: Option<LockHolder>| {
        lock_state(root, &path, known).map(|holder| Lock { path, holder })
    };
    let ns = |s: &sidecar::Namespace, o: &Opened, lock: Option<String>, index: Option<String>| {
        Namespace {
            name: s.name.into(),
            dir: s.dir.into(),
            supported: s.current,
            stamp: stamp(root, s),
            lock: lock.and_then(|path| observed_lock(path, o.lock)),
            index,
            error: o.error.clone(),
        }
    };
    Store {
        root: Some(root.display().to_string()),
        namespaces: vec![
            ns(
                &cv_notes::disk::SIDECAR,
                &opened.research,
                Some(cv_notes::disk::WRITER_LOCK.into()),
                research_index,
            ),
            ns(
                &cv_store::audit::SCHEMA,
                &opened.audit,
                Some(audit_lock),
                None,
            ),
            ns(
                &cv_ledger::journal::SIDECAR,
                &opened.ledger,
                Some(cv_ledger::journal::WRITER_LOCK_REL.into()),
                ledger_index,
            ),
            ns(
                &imports_store::SCHEMA,
                &opened.imports,
                Some(format!(
                    "{}/{}",
                    imports_store::DIR,
                    imports_store::REVIEW_LOCK
                )),
                None,
            ),
            ns(
                &cv_store::content_audit::SCHEMA,
                &opened.content_audit,
                None,
                None,
            ),
            ns(
                &cv_store::docs::SCHEMA,
                &opened.journal,
                Some(cv_store::docs::WRITER_LOCK_REL.into()),
                journal_index,
            ),
        ],
        imports: Some(imports_health(root)),
        content_audit: Some(content_audit_health(root)),
    }
}

/// The fixture demo: what the captured session says about its compiler.
pub fn fixture(corpus: &str, engine: &dyn cv_core::engine::Engine) -> EngineState {
    let info = engine.locate().ok();
    EngineState::Fixture {
        corpus: corpus.into(),
        version: info
            .as_ref()
            .map_or_else(|| "unknown".into(), |i| i.version.clone()),
        vcs_revision: info.and_then(|i| i.vcs_revision),
    }
}
