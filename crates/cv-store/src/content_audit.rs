//! `.cv/content-audit/` — durable evidence for `boris-content-audit` runs.
//!
//! This is a sibling of `.cv/audit/` on purpose. `.cv/audit/` is the
//! findings-lifecycle namespace; nesting tool output there would couple these
//! report trees to that namespace's schema stamp and migrations. This namespace
//! has its own stamp and evolves independently.
//!
//! One directory per run:
//!
//! - `<run-id>/run.json`: schema-versioned Capture Vector metadata, written
//!   before spawn and atomically rewritten when the process is classified;
//! - `<run-id>/run.lock`: the per-run write capability, never deleted or
//!   truncated;
//! - `<run-id>/stderr.log`: capped raw process stderr bytes; `run.json` keeps
//!   only their length and sha256;
//! - `<run-id>/out/`: the audit tool's `--out`, exactly as the tool wrote it.
//!
//! `out` is tool-owned. Capture Vector metadata deliberately sits beside it,
//! never inside it, because the tool may atomically replace or refuse a tree
//! containing foreign files. Each attempt receives a fresh run directory and
//! therefore a fresh `out`: an old report remains byte-addressable as a later
//! delta input, and a failed rerun cannot masquerade as the earlier success.
//! The sibling stage/backup names the tool may leave inside the run directory
//! are tool-owned evidence too; readers do not clean or reinterpret them.
//!
//! A record whose lifecycle is still `running` after its lock is released is
//! interrupted evidence. Reopening never rewrites that record to look finished.

use crate::sidecar::{ADOPT_UNSTAMPED, Namespace};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub mod evidence;

pub use evidence::{
    ReportEvidence, ReportState, RetentionOutcome, RetentionPolicy, RunInspection,
    enforce_retention, hash_tool_artifacts, inspect, series_key,
};

pub const DIR: &str = ".cv/content-audit";
pub const RECORD: &str = "run.json";
pub const OUT: &str = "out";
pub const RUN_LOCK: &str = "run.lock";
pub const STDERR_LOG: &str = "stderr.log";
/// `format` of a [`RunRecord`].
pub const RECORD_FORMAT: &str = "cv-content-audit-run";
/// Version of `<run-id>/run.json` written by this build. Version 1 records
/// are still read; version 2 adds generic-mode rule-pack/findings linkage as
/// additive evidence while preserving the poetry fields.
pub const RECORD_SCHEMA_VERSION: u32 = 2;
const MIN_READABLE_RECORD_SCHEMA_VERSION: u32 = 1;
/// Version of the content-audit namespace layout.
pub const NAMESPACE_SCHEMA_VERSION: u32 = 1;
/// The process adapter captures at most 8 MiB per stream. Keeping the same
/// cap here means a successfully captured stderr stream is complete evidence;
/// larger input is refused instead of silently turning a prefix into truth.
pub const STDERR_CAP: u64 = 8 * 1024 * 1024;
/// Per-report-tree measurement bound. JSON-only trees are normally small;
/// this bound exists mostly because `--format=html`/`all` emits `site/`.
pub const REPORT_TREE_BYTES_CAP: u64 = 64 * 1024 * 1024;
/// Defensive entry bound while measuring tool-owned report trees.
pub const REPORT_TREE_ENTRIES_CAP: u64 = 4096;

pub const SCHEMA: Namespace = Namespace {
    name: "content-audit",
    dir: DIR,
    current: NAMESPACE_SCHEMA_VERSION,
    migrations: &[ADOPT_UNSTAMPED],
};

/// The tool binary as the version gate observed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedTool {
    pub tool_id: String,
    pub source: String,
    pub path: String,
    /// Optional one-line `--build-info` provenance document. This is evidence
    /// only; the exact version gate remains the authoritative usability check.
    pub build_info_raw: Option<String>,
}

/// The audited source spelling. Paths are evidence spellings, not durable
/// identity; `.cv/` itself belongs to one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedSource {
    pub root: String,
    pub root_sha256: String,
    /// Workspace-relative content root spelling passed to the tool.
    pub content_root: String,
    pub revision: Option<String>,
}

/// Policy file identity without copying the policy into `.cv`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedPolicy {
    pub path: String,
    pub path_sha256: String,
    /// sha256 of the policy bytes at record time.
    pub digest: String,
    pub bytes: u64,
}

/// Rule-pack file identity without copying the pack into `.cv`. The digest is
/// of the exact transported bytes; upstream's canonical pack digest remains
/// inside findings.v1.json and is never recomputed here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedRulePack {
    pub path: String,
    pub path_sha256: String,
    pub digest: String,
    pub bytes: u64,
}

/// The schema-v1 report a run consumed for delta comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviousReportLink {
    /// The retained Capture Vector run that produced it, when known.
    pub run_id: Option<String>,
    /// Validated absolute spelling passed as `--previous-report`.
    pub path: String,
    pub path_sha256: String,
    /// sha256 and byte length of the report bytes when the run was prepared.
    pub report_sha256: String,
    pub report_bytes: u64,
}

/// The generic findings document a run consumed for factual baseline comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviousFindingsLink {
    /// The retained Capture Vector run that produced it, when known.
    pub run_id: Option<String>,
    /// Validated absolute spelling passed as `--previous-findings`.
    pub path: String,
    pub path_sha256: String,
    /// sha256 and byte length of the findings bytes when the run was prepared.
    pub findings_sha256: String,
    pub findings_bytes: u64,
}

/// Persisted lifecycle. `Interrupted` is deliberately not written: it is the
/// honest reconstruction of `Running` plus a free lock after reopening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredLifecycle {
    Running,
    Refused,
    Finished,
}

/// Process-exit vocabulary mirrored from the pinned audit adapter. `Cancelled`
/// is an app-side process ending, so it is evidence even though the upstream
/// exit-code table has no code for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitClassification {
    Completed,
    CompletedNoSelectedFindings,
    CompletedWithSelectedFindings,
    UsageError,
    IoOrOwnershipError,
    ContractInputError,
    SystemFailure,
    Cancelled,
}

/// Output-path transition evidence mirrored from the adapter boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputTransition {
    AbsentToDirectory,
    DirectoryIdentityChanged,
    DirectoryIdentityUnchanged,
    Other,
    IdentityUnknown,
}

/// Whether the post-process tree had the pinned publication shape. This is
/// filesystem consistency evidence, never causal proof that the process wrote
/// those bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactConsistency {
    ConsistentWithPinnedPublication,
    InconsistentWithPinnedPublication,
    NotCompletionEvidence,
}

/// Adapter artifact observations, stored with paths relative to `out/` in
/// portable `/`-separated form rather than as host-specific absolute paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactEvidence {
    pub consistency: ArtifactConsistency,
    pub output_transition: Option<OutputTransition>,
    pub expected: Vec<String>,
    pub present: Vec<String>,
    pub missing: Vec<String>,
    pub invalid: Vec<String>,
    pub same_object_at_path: Vec<String>,
    pub identity_unknown: Vec<String>,
}

impl ArtifactEvidence {
    pub fn not_completion() -> Self {
        Self {
            consistency: ArtifactConsistency::NotCompletionEvidence,
            output_transition: None,
            expected: Vec::new(),
            present: Vec::new(),
            missing: Vec::new(),
            invalid: Vec::new(),
            same_object_at_path: Vec::new(),
            identity_unknown: Vec::new(),
        }
    }
}

/// sha256 and byte length of one regular file in `out/` at classification
/// time. `path` is relative to `out/` and uses `/` separators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactHash {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

/// Terminal process evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finished {
    /// `None` when the process ended by signal or Capture Vector stopped it.
    pub exit_code: Option<i32>,
    pub exit: ExitClassification,
    /// How the process ended, e.g. `exited 0` or `signal 9`.
    pub outcome: String,
    pub duration_ms: u64,
    pub artifacts: ArtifactEvidence,
    /// Hashes of every expected artifact that was a regular file when the
    /// process was classified, including files whose content made the tree
    /// inconsistent. Later scans compare against these hashes rather than
    /// decoding report semantics.
    pub artifact_hashes: Vec<ArtifactHash>,
}

/// `<run-id>/run.json`. The argv is the typed-adapter argv after the binary,
/// rendered as UTF-8 evidence strings. That adapter has no secret-bearing flag
/// or free-form escape hatch;
/// callers must not weaken it by hand-editing secret values into argv.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    pub format: String,
    pub schema_version: u32,
    pub run_id: String,
    pub lifecycle: StoredLifecycle,
    pub mode: String,
    pub page_family: String,
    pub tool: RecordedTool,
    pub source: RecordedSource,
    pub policy: Option<RecordedPolicy>,
    /// Repeatable collection filters in the exact argv order.
    pub collections: Vec<String>,
    pub report_format: String,
    pub fail_on: String,
    pub quiet: bool,
    pub argv: Vec<String>,
    pub previous_report: Option<PreviousReportLink>,
    #[serde(default)]
    pub rule_pack: Option<RecordedRulePack>,
    #[serde(default)]
    pub previous_findings: Option<PreviousFindingsLink>,
    pub started_ms: i64,
    pub finished: Option<Finished>,
    /// Pre-spawn adapter/store refusal, in plain language.
    pub refused: Option<String>,
    pub stderr_sha256: Option<String>,
    pub stderr_bytes: Option<u64>,
}

impl RunRecord {
    pub fn started(
        run_id: impl Into<String>,
        mode: impl Into<String>,
        page_family: impl Into<String>,
        tool: RecordedTool,
        source: RecordedSource,
        started_ms: i64,
    ) -> Self {
        Self {
            format: RECORD_FORMAT.into(),
            schema_version: RECORD_SCHEMA_VERSION,
            run_id: run_id.into(),
            lifecycle: StoredLifecycle::Running,
            mode: mode.into(),
            page_family: page_family.into(),
            tool,
            source,
            policy: None,
            collections: Vec::new(),
            report_format: String::new(),
            fail_on: String::new(),
            quiet: false,
            argv: Vec::new(),
            previous_report: None,
            rule_pack: None,
            previous_findings: None,
            started_ms,
            finished: None,
            refused: None,
            stderr_sha256: None,
            stderr_bytes: None,
        }
    }

    pub fn refuse(&mut self, reason: impl Into<String>) {
        self.lifecycle = StoredLifecycle::Refused;
        self.refused = Some(reason.into());
    }

    pub fn finish(&mut self, finished: Finished) {
        self.lifecycle = StoredLifecycle::Finished;
        self.finished = Some(finished);
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn path_sha256(path: &str) -> String {
    sha256_hex(path.as_bytes())
}

pub use crate::run_layout::{Error, RunLock, RunProbe};

pub(crate) fn is_link(p: &Path) -> Result<bool, Error> {
    crate::run_layout::is_link(p)
}

fn entry_is_real_dir(entry: &std::fs::DirEntry) -> Result<bool, Error> {
    crate::run_layout::entry_is_real_dir(entry)
}

pub(crate) fn refuse_links(paths: &[&Path]) -> Result<(), Error> {
    crate::run_layout::refuse_links(paths)
}

fn ensure_schema(root: &Path) -> Result<(), Error> {
    crate::run_layout::ensure_schema(root, &SCHEMA)
}

/// `<root>/.cv/content-audit/<run_id>`.
pub fn run_dir(root: &Path, run_id: &str) -> Result<PathBuf, Error> {
    crate::run_layout::run_dir(root, DIR, run_id)
}

/// Claim a fresh run id. Exactly one winner can create the directory; a crash
/// after creation leaves explicit partial evidence rather than a reusable id.
pub fn claim_run(root: &Path, run_id: &str) -> Result<RunLock, Error> {
    crate::run_layout::claim_run(root, &SCHEMA, RUN_LOCK, run_id)
}

/// Lock an existing run for a terminal/repair write by the operation that owns it.
pub fn lock_run(root: &Path, run_id: &str) -> Result<RunLock, Error> {
    crate::run_layout::lock_run(root, DIR, RUN_LOCK, run_id)
}

/// Observe a run lock without creating or modifying anything.
pub fn probe_run(root: &Path, run_id: &str) -> Result<RunProbe, Error> {
    crate::run_layout::probe_run(root, DIR, RUN_LOCK, run_id)
}

pub(crate) fn write_atomic_in_run(dir: &Path, target: &str, bytes: &[u8]) -> Result<(), Error> {
    crate::run_layout::write_atomic_in_run(dir, target, bytes)
}

/// Write complete raw stderr bytes inside the locked run and return
/// `(byte_len, sha256)` metadata for `run.json`. Oversize input is refused;
/// the adapter's equal capture bound keeps successful process evidence complete.
pub fn write_stderr(lock: &RunLock, bytes: &[u8]) -> Result<(u64, String), Error> {
    let len = bytes.len() as u64;
    if len > STDERR_CAP {
        return Err(Error::StderrTooLarge {
            bytes: len,
            cap: STDERR_CAP,
        });
    }
    crate::run_layout::write_stderr(lock, &SCHEMA, STDERR_LOG, bytes, sha256_hex)
}

/// Atomically write or rewrite `record` inside its locked run directory.
pub fn write(lock: &RunLock, record: &RunRecord) -> Result<PathBuf, Error> {
    if record.run_id != lock.run_id {
        return Err(Error::LockMismatch {
            lock: lock.run_id.clone(),
            record: record.run_id.clone(),
        });
    }
    if record.schema_version != RECORD_SCHEMA_VERSION {
        return Err(Error::Io(invalid(format!(
            "schema_version {} is not current write schema {RECORD_SCHEMA_VERSION}",
            record.schema_version
        ))));
    }
    validate_record_shape(record).map_err(Error::Io)?;
    let root = &lock.root;
    let dir = &lock.dir;
    let path = dir.join(RECORD);
    refuse_links(&[&root.join(".cv"), &root.join(DIR), dir, &path])?;
    ensure_schema(root)?;
    let mut bytes = serde_json::to_vec_pretty(record).map_err(Error::Json)?;
    bytes.push(b'\n');
    write_atomic_in_run(dir, RECORD, &bytes)?;
    Ok(dir.clone())
}

fn invalid(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message.into())
}

fn validate_record_shape(record: &RunRecord) -> Result<(), std::io::Error> {
    if record.format != RECORD_FORMAT {
        return Err(invalid(format!(
            "format {:?} is not {RECORD_FORMAT}",
            record.format
        )));
    }
    if !(MIN_READABLE_RECORD_SCHEMA_VERSION..=RECORD_SCHEMA_VERSION)
        .contains(&record.schema_version)
    {
        return Err(invalid(format!(
            "schema_version {} is outside {MIN_READABLE_RECORD_SCHEMA_VERSION}..={RECORD_SCHEMA_VERSION}",
            record.schema_version
        )));
    }
    match record.mode.as_str() {
        "poetry" => {}
        "generic" if record.schema_version >= 2 => {}
        _ => return Err(invalid(format!("unknown audit mode {:?}", record.mode))),
    }
    let resolved_family = matches!(
        record.page_family.as_str(),
        "markdown" | "textile" | "cooklang"
    );
    let unresolved_refusal = record.page_family == "unknown" && record.refused.is_some();
    if !resolved_family && !unresolved_refusal {
        return Err(invalid(format!(
            "unknown audit page family {:?}",
            record.page_family
        )));
    }
    let format_ok = if record.mode == "generic" {
        record.report_format == "findings"
    } else {
        matches!(
            record.report_format.as_str(),
            "json" | "markdown" | "html" | "all"
        )
    };
    if !format_ok {
        return Err(invalid(format!(
            "unknown audit report format {:?} for mode {:?}",
            record.report_format, record.mode
        )));
    }
    if !matches!(record.fail_on.as_str(), "none" | "structural" | "policy") {
        return Err(invalid(format!(
            "unknown audit fail-on choice {:?}",
            record.fail_on
        )));
    }
    match record.lifecycle {
        StoredLifecycle::Running if record.finished.is_some() || record.refused.is_some() => {
            Err(invalid("a running record has terminal evidence"))
        }
        StoredLifecycle::Refused if record.refused.is_none() => {
            Err(invalid("a refused record has no refusal reason"))
        }
        StoredLifecycle::Finished if record.finished.is_none() => {
            Err(invalid("a finished record has no process evidence"))
        }
        _ => Ok(()),
    }
}

/// Effective lifecycle after reopening, including interruption reconstruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Running,
    Interrupted,
    Refused,
    Finished,
    Unknown,
}

/// One `<run-id>/` directory as found on disk.
#[derive(Debug)]
pub struct RunDir {
    pub id: String,
    pub dir: PathBuf,
    /// Why `run.json` is missing or unreadable, otherwise the record.
    pub record: Result<RunRecord, String>,
    /// Lock state used to reconstruct interruption; stringly typed so one bad
    /// run cannot make the whole namespace scan fail.
    pub lock: Result<RunProbe, String>,
}

impl RunDir {
    pub fn out(&self) -> PathBuf {
        self.dir.join(OUT)
    }

    pub fn lifecycle(&self) -> Lifecycle {
        let Ok(record) = &self.record else {
            return Lifecycle::Unknown;
        };
        match record.lifecycle {
            StoredLifecycle::Finished => Lifecycle::Finished,
            StoredLifecycle::Refused => Lifecycle::Refused,
            StoredLifecycle::Running => match self.lock {
                Ok(RunProbe::Held) => Lifecycle::Running,
                Ok(RunProbe::Free | RunProbe::Missing) => Lifecycle::Interrupted,
                Err(_) => Lifecycle::Unknown,
            },
        }
    }
}

fn read_record(path: &Path) -> Result<RunRecord, String> {
    if is_link(path).map_err(|e| e.to_string())? {
        return Err(format!("{RECORD} is a symlink"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{RECORD}: {e}"))?;
    #[derive(Deserialize)]
    struct Header {
        format: String,
        schema_version: u64,
    }
    let h: Header =
        serde_json::from_slice(&bytes).map_err(|e| format!("{RECORD} is not valid: {e}"))?;
    if h.format != RECORD_FORMAT {
        return Err(format!(
            "{RECORD} format {:?} is not {RECORD_FORMAT}",
            h.format
        ));
    }
    if !(u64::from(MIN_READABLE_RECORD_SCHEMA_VERSION)..=u64::from(RECORD_SCHEMA_VERSION))
        .contains(&h.schema_version)
    {
        return Err(format!(
            "{RECORD} schema_version {} is not supported (this build reads {MIN_READABLE_RECORD_SCHEMA_VERSION}..={RECORD_SCHEMA_VERSION})",
            h.schema_version
        ));
    }
    let record: RunRecord =
        serde_json::from_slice(&bytes).map_err(|e| format!("{RECORD} is not valid: {e}"))?;
    validate_record_shape(&record).map_err(|e| e.to_string())?;
    Ok(record)
}

/// Every run directory under `.cv/content-audit/`, sorted by id. Read-only:
/// no stamp is written and malformed evidence is represented, not repaired.
/// Symlinked entries are skipped rather than followed.
pub fn scan(root: &Path) -> Result<Vec<RunDir>, Error> {
    let base = root.join(DIR);
    refuse_links(&[&root.join(".cv"), &base])?;
    let entries = match std::fs::read_dir(&base) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for e in entries {
        let e = e?;
        if !entry_is_real_dir(&e)? {
            continue;
        }
        let Ok(id) = e.file_name().into_string() else {
            continue;
        };
        let dir = e.path();
        let record = read_record(&dir.join(RECORD));
        let lock = probe_run(root, &id).map_err(|err| err.to_string());
        out.push(RunDir {
            id,
            dir,
            record,
            lock,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}
