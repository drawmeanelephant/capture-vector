//! Read-side verification and retention for content-audit evidence.
//!
//! Verification compares the tool-owned tree with the hashes recorded at
//! process-classification time. It deliberately does not decode report JSON or
//! infer findings: report semantics belong to `cv-contracts`, while this store
//! must preserve missing/corrupt evidence even when bytes no longer decode.

use super::{
    ArtifactConsistency, ArtifactHash, Error, Lifecycle, OUT, REPORT_TREE_BYTES_CAP,
    REPORT_TREE_ENTRIES_CAP, RunDir, RunLock, RunRecord, scan,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Product-facing evidence condition. The distinction matters: a missing
/// primary report is absent evidence, never a clean zero-finding audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportState {
    /// No finished process/publication exists to inspect.
    NotApplicable,
    /// The process failed before publication-shape evidence was meaningful.
    NotCompletionEvidence,
    /// Recorded artifact hashes still match this run's complete tree.
    Intact,
    /// Intact, but a newer intact run exists for the same audit series.
    Superseded,
    /// Non-primary artifacts are absent; primary report evidence remains.
    Partial,
    /// Bytes, file types, ownership shape, or unexpected files no longer match.
    Corrupt,
    /// A primary report artifact or the entire `out/` tree is absent.
    Missing,
    /// The tree exceeds the store's documented measurement bound.
    Oversized,
}

/// Read-only verification result for one run's tool-owned report tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportEvidence {
    pub state: ReportState,
    /// Artifact paths absent from `out/`, portable and relative to `out/`.
    pub missing: Vec<String>,
    /// Concrete corruption/ownership/mutation observations.
    pub problems: Vec<String>,
    /// Regular-file bytes measured under `out/` and tool-owned partial-tree
    /// siblings before caps stopped the walk.
    pub bytes: u64,
    /// Directory entries measured under `out/` and tool-owned partial-tree
    /// siblings before caps stopped the walk.
    pub entries: u64,
}

/// A run directory plus reconstructed lifecycle and current report condition.
#[derive(Debug)]
pub struct RunInspection {
    pub run: RunDir,
    pub lifecycle: Lifecycle,
    pub report: ReportEvidence,
}

/// Retention limits. The defaults are intentionally finite because HTML
/// publication emits a `site/` tree, not just two small JSON reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Maximum retained run directories when enough candidates can be pruned.
    pub max_runs: usize,
    /// Maximum aggregate regular-file bytes in retained report trees when
    /// enough candidates can be pruned.
    pub max_report_bytes: u64,
    /// A single tree larger than this is oversized evidence.
    pub max_run_report_bytes: u64,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            max_runs: 32,
            max_report_bytes: 256 * 1024 * 1024,
            max_run_report_bytes: REPORT_TREE_BYTES_CAP,
        }
    }
}

/// What one explicit retention pass did. Nothing is pruned by scanning alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionOutcome {
    pub scanned_runs: usize,
    pub pruned: Vec<String>,
    pub skipped: Vec<(String, String)>,
    pub retained_runs: usize,
    pub report_bytes_before: u64,
    pub report_bytes_after: u64,
    /// True when protected evidence still exceeds the requested bounds.
    pub over_budget: bool,
}

fn invalid(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message.into())
}

fn portable_relative(path: &Path) -> Result<String, Error> {
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(part) = component else {
            return Err(invalid(format!(
                "artifact path {} is not a portable relative path",
                path.display()
            ))
            .into());
        };
        let Some(part) = part.to_str() else {
            return Err(invalid("artifact path is not UTF-8 evidence").into());
        };
        parts.push(part);
    }
    if parts.is_empty() {
        return Err(invalid("artifact path is empty").into());
    }
    Ok(parts.join("/"))
}

fn hash_file(path: &Path) -> Result<(u64, String), String> {
    let before = std::fs::symlink_metadata(path).map_err(|e| format!("stat: {e}"))?;
    if crate::paths::is_link(&before) || !before.is_file() {
        return Err("not a regular file".into());
    }
    let mut file =
        crate::open::open_existing_no_follow(path, false).map_err(|e| format!("open: {e}"))?;
    let mut hasher = Sha256::new();
    let mut bytes = 0_u64;
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        bytes = bytes.saturating_add(n as u64);
        hasher.update(&buf[..n]);
    }
    let after = std::fs::symlink_metadata(path).map_err(|e| format!("restat: {e}"))?;
    if crate::paths::is_link(&after) || !after.is_file() || after.len() != bytes {
        return Err("changed while hashing".into());
    }
    let digest = hasher.finalize();
    Ok((bytes, digest.iter().map(|b| format!("{b:02x}")).collect()))
}

/// Hash adapter-reported artifact files inside this run's `out/`.
///
/// Paths outside `out/` are rejected. The result is stable-sorted by portable
/// relative path so equivalent publications produce equivalent evidence.
pub fn hash_tool_artifacts(
    lock: &RunLock,
    artifacts: &[PathBuf],
) -> Result<Vec<ArtifactHash>, Error> {
    let out = lock.out();
    super::refuse_links(&[
        &lock.root().join(".cv"),
        &lock.root().join(super::DIR),
        lock.dir(),
        &out,
    ])?;
    let mut hashed = Vec::new();
    for artifact in artifacts {
        let rel = artifact
            .strip_prefix(&out)
            .map_err(|_| Error::ArtifactOutside(artifact.clone()))?;
        let rel = portable_relative(rel)?;
        let confined = crate::paths::confined_file(&out, Path::new(&rel))?;
        let (bytes, sha256) =
            hash_file(&confined).map_err(|e| invalid(format!("{}: {e}", artifact.display())))?;
        hashed.push(ArtifactHash {
            path: rel,
            sha256,
            bytes,
        });
    }
    hashed.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(hashed)
}

#[derive(Debug, Default)]
struct TreeMeasure {
    files: BTreeMap<String, u64>,
    dirs: BTreeSet<String>,
    bytes: u64,
    entries: u64,
    problems: Vec<String>,
    missing_out: bool,
    truncated: bool,
}

fn rel_under(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    portable_relative(rel).ok()
}

fn measure_tree(out: &Path) -> TreeMeasure {
    let mut measure = TreeMeasure::default();
    let meta = match std::fs::symlink_metadata(out) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            measure.missing_out = true;
            return measure;
        }
        Err(e) => {
            measure.problems.push(format!("out: stat failed: {e}"));
            return measure;
        }
    };
    if crate::paths::is_link(&meta) || !meta.is_dir() {
        measure
            .problems
            .push("out is not an ordinary directory".into());
        return measure;
    }
    let mut stack = vec![out.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if measure.truncated {
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                measure
                    .problems
                    .push(format!("{}: read_dir failed: {e}", dir.display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    measure
                        .problems
                        .push(format!("{}: directory entry failed: {e}", dir.display()));
                    continue;
                }
            };
            measure.entries = measure.entries.saturating_add(1);
            if measure.entries > REPORT_TREE_ENTRIES_CAP {
                measure.truncated = true;
                break;
            }
            let path = entry.path();
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) => {
                    measure
                        .problems
                        .push(format!("{}: stat failed: {e}", path.display()));
                    continue;
                }
            };
            if crate::paths::is_link(&meta) {
                measure.problems.push(format!(
                    "{}: symlink inside tool-owned output",
                    path.display()
                ));
                continue;
            }
            if meta.is_dir() {
                if let Some(rel) = rel_under(out, &path) {
                    measure.dirs.insert(rel);
                } else {
                    measure
                        .problems
                        .push(format!("{}: non-portable artifact path", path.display()));
                }
                stack.push(path);
            } else if meta.is_file() {
                measure.bytes = measure.bytes.saturating_add(meta.len());
                if let Some(rel) = rel_under(out, &path) {
                    measure.files.insert(rel, meta.len());
                } else {
                    measure
                        .problems
                        .push(format!("{}: non-portable artifact path", path.display()));
                }
                if measure.bytes > REPORT_TREE_BYTES_CAP {
                    measure.truncated = true;
                    break;
                }
            } else {
                measure
                    .problems
                    .push(format!("{}: non-regular output entry", path.display()));
            }
        }
    }
    measure
}

/// Measure `out/` plus the tool-owned stage/backup siblings that can remain
/// after an interrupted atomic publication. Artifact identity checks apply
/// only to `out/`; the siblings contribute bytes/entries so HTML-sized partial
/// trees cannot evade retention merely because the final rename never happened.
fn measure_run_output_area(run: &RunDir) -> TreeMeasure {
    let mut combined = measure_tree(&run.out());
    for suffix in [".boris-content-audit-stage", ".boris-content-audit-backup"] {
        if combined.truncated {
            break;
        }
        let path = run.dir.join(format!("{OUT}{suffix}"));
        let extra = measure_tree(&path);
        if extra.missing_out && extra.problems.is_empty() {
            continue;
        }
        combined.bytes = combined.bytes.saturating_add(extra.bytes);
        combined.entries = combined.entries.saturating_add(extra.entries);
        combined.truncated |= extra.truncated;
        for problem in extra.problems {
            combined.problems.push(format!("{OUT}{suffix}: {problem}"));
        }
    }
    if combined.entries > REPORT_TREE_ENTRIES_CAP {
        combined.truncated = true;
    }
    combined
}

fn primary_artifacts(record: &super::RunRecord) -> Vec<&'static str> {
    if record.mode == "generic" {
        let mut out = vec!["findings.v1.json"];
        if record.previous_findings.is_some() {
            out.push("baseline.v1.json");
        }
        return out;
    }
    match record.report_format.as_str() {
        "json" => vec!["report.json", "report.v2.json"],
        "markdown" => vec!["REPORT.md"],
        "html" => vec!["site/index.html"],
        "all" => vec![
            "report.json",
            "report.v2.json",
            "REPORT.md",
            "site/index.html",
        ],
        _ => Vec::new(),
    }
}

fn validate_recorded_path(path: &str) -> Result<(), String> {
    let rel = Path::new(path);
    if rel.is_absolute() || path.contains('\\') {
        return Err("recorded artifact path is not portable relative".into());
    }
    for component in rel.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err("recorded artifact path is not confined".into());
        }
    }
    Ok(())
}

enum VerifyOne {
    Intact,
    Corrupt(String),
    Oversized,
}

fn verify_one(out: &Path, recorded: &ArtifactHash, measured_bytes: u64) -> VerifyOne {
    if let Err(e) = validate_recorded_path(&recorded.path) {
        return VerifyOne::Corrupt(e);
    }
    let path = match crate::paths::confined_file(out, Path::new(&recorded.path)) {
        Ok(path) => path,
        Err(e) => return VerifyOne::Corrupt(format!("confine: {e}")),
    };
    if measured_bytes > REPORT_TREE_BYTES_CAP {
        return VerifyOne::Oversized;
    }
    let (bytes, sha256) = match hash_file(&path) {
        Ok(hash) => hash,
        Err(e) => return VerifyOne::Corrupt(e),
    };
    if bytes != recorded.bytes {
        return VerifyOne::Corrupt(format!(
            "byte length changed from {} to {bytes}",
            recorded.bytes
        ));
    }
    if sha256 != recorded.sha256 {
        return VerifyOne::Corrupt("sha256 changed".into());
    }
    VerifyOne::Intact
}

fn measured_only(state: ReportState, tree: &TreeMeasure) -> ReportEvidence {
    ReportEvidence {
        state,
        missing: Vec::new(),
        problems: tree.problems.clone(),
        bytes: tree.bytes,
        entries: tree.entries,
    }
}

fn classification_shape_evidence(
    finished: &super::Finished,
    tree: &TreeMeasure,
    missing: &mut Vec<String>,
    problems: &mut Vec<String>,
) {
    // A tree cannot become clean merely because inconsistent bytes remain
    // unchanged. Hash equality detects later mutation; these persisted
    // adapter observations preserve that the original publication shape was
    // already invalid or inconclusive.
    for path in &finished.artifacts.invalid {
        problems.push(format!(
            "{path}: invalid artifact at process classification"
        ));
    }
    for path in &finished.artifacts.same_object_at_path {
        problems.push(format!(
            "{path}: reused the pre-run filesystem object at process classification"
        ));
    }
    for path in &finished.artifacts.identity_unknown {
        problems.push(format!(
            "{path}: filesystem identity was unknown at process classification"
        ));
    }
    if matches!(
        finished.artifacts.output_transition,
        Some(
            super::OutputTransition::DirectoryIdentityUnchanged
                | super::OutputTransition::Other
                | super::OutputTransition::IdentityUnknown
        )
    ) {
        problems.push("output-path transition was inconsistent at process classification".into());
    }
    for path in &finished.artifacts.missing {
        if validate_recorded_path(path).is_err() {
            problems.push(format!("{path}: invalid recorded missing path"));
            continue;
        }
        if tree.files.contains_key(path) {
            problems.push(format!(
                "{path}: missing at process classification but present now"
            ));
        } else {
            missing.push(path.clone());
        }
    }
}

fn report_for(run: &RunDir) -> ReportEvidence {
    let out = run.out();
    let tree = measure_run_output_area(run);
    let Ok(record) = &run.record else {
        return measured_only(ReportState::NotApplicable, &tree);
    };
    let Some(finished) = &record.finished else {
        return measured_only(ReportState::NotApplicable, &tree);
    };
    if finished.artifacts.consistency == ArtifactConsistency::NotCompletionEvidence {
        return measured_only(ReportState::NotCompletionEvidence, &tree);
    }
    let mut missing = Vec::new();
    let mut problems = tree.problems.clone();
    if finished.artifact_hashes.is_empty() {
        problems.push("finished publication evidence records no artifact hashes".into());
    }
    classification_shape_evidence(finished, &tree, &mut missing, &mut problems);
    let primary: HashSet<&str> = primary_artifacts(record).into_iter().collect();
    let mut expected = HashSet::new();
    if !tree.missing_out {
        // The classification record is the authority for the required shape:
        // hashing necessarily omits artifacts that were absent at publication.
        // Schema-v1 records did not carry that shape, so fall back to hashes.
        if finished.artifacts.expected.is_empty() {
            for artifact in &finished.artifact_hashes {
                expected.insert(artifact.path.clone());
            }
        } else {
            for path in &finished.artifacts.expected {
                if validate_recorded_path(path).is_err() {
                    problems.push(format!("{path}: invalid recorded expected path"));
                    continue;
                }
                expected.insert(path.clone());
            }
        }
        let mut hashed = HashSet::new();
        for artifact in &finished.artifact_hashes {
            if !hashed.insert(artifact.path.clone()) {
                problems.push(format!("{}: duplicate recorded artifact", artifact.path));
            }
            expected.insert(artifact.path.clone());
            if validate_recorded_path(&artifact.path).is_err() {
                problems.push(format!("{}: invalid recorded path", artifact.path));
                continue;
            }
            let Some(&measured_bytes) = tree.files.get(&artifact.path) else {
                // Once a size cap truncates the walk, absence from the partial
                // measurement is unknown rather than missing evidence.
                if !tree.truncated {
                    missing.push(artifact.path.clone());
                }
                continue;
            };
            match verify_one(&out, artifact, measured_bytes) {
                VerifyOne::Intact => {}
                VerifyOne::Oversized => {}
                VerifyOne::Corrupt(e) => problems.push(format!("{}: {e}", artifact.path)),
            }
        }
        for actual in tree.files.keys() {
            if !expected.contains(actual) {
                problems.push(format!(
                    "{actual}: unexpected file inside tool-owned output"
                ));
            }
        }
        let mut expected_dirs = HashSet::new();
        for artifact in &finished.artifact_hashes {
            let mut parent = Path::new(&artifact.path).parent();
            while let Some(dir) = parent {
                if dir.as_os_str().is_empty() {
                    break;
                }
                expected_dirs.insert(dir.to_string_lossy().replace('\\', "/"));
                parent = dir.parent();
            }
        }
        for actual in &tree.dirs {
            if !expected_dirs.contains(actual) {
                problems.push(format!(
                    "{actual}: unexpected directory inside tool-owned output"
                ));
            }
        }
    } else {
        missing.extend(primary.iter().map(|p| (*p).to_owned()));
        if missing.is_empty() {
            missing.push("<out>".into());
        }
    }
    missing.sort();
    missing.dedup();
    problems.sort();
    problems.dedup();
    let artifact_oversized = finished.artifact_hashes.iter().any(|artifact| {
        tree.files
            .get(&artifact.path)
            .is_some_and(|bytes| *bytes > REPORT_TREE_BYTES_CAP)
    });
    let oversized = tree.bytes > REPORT_TREE_BYTES_CAP
        || tree.entries > REPORT_TREE_ENTRIES_CAP
        || tree.truncated
        || artifact_oversized;
    let missing_primary = missing.iter().any(|p| primary.contains(p.as_str()));
    let state = if tree.missing_out || missing_primary {
        ReportState::Missing
    } else if !problems.is_empty() {
        ReportState::Corrupt
    } else if !missing.is_empty() {
        ReportState::Partial
    } else if oversized {
        ReportState::Oversized
    } else {
        ReportState::Intact
    };
    ReportEvidence {
        state,
        missing,
        problems,
        bytes: tree.bytes,
        entries: tree.entries,
    }
}

/// The audit-configuration series used only to recognize supersession. Source
/// bytes are not part of the key: changed content is exactly why a newer run
/// supersedes older evidence for the same source root. `fail_on`, `quiet`, and
/// revision likewise do not change the report artifact shape.
pub fn series_key(record: &RunRecord) -> String {
    let policy = record
        .policy
        .as_ref()
        .map(|p| p.digest.as_str())
        .unwrap_or("-");
    let mut key = String::new();
    let mut field = |value: &str| {
        key.push_str(&value.len().to_string());
        key.push(':');
        key.push_str(value);
        key.push(';');
    };
    field(&record.mode);
    field(&record.page_family);
    field(&record.source.root_sha256);
    field(&record.source.content_root);
    field(policy);
    let rule_pack = record
        .rule_pack
        .as_ref()
        .map(|p| p.digest.as_str())
        .unwrap_or("-");
    field(rule_pack);
    field(&record.collections.len().to_string());
    for collection in &record.collections {
        field(collection);
    }
    field(&record.report_format);
    key
}

fn supersede_latest_usable(items: &mut [RunInspection]) {
    let mut latest: HashMap<String, (i64, String)> = HashMap::new();
    for item in items.iter() {
        if item.report.state != ReportState::Intact {
            continue;
        }
        let Ok(record) = &item.run.record else {
            continue;
        };
        let key = series_key(record);
        let candidate = (record.started_ms, item.run.id.clone());
        if latest.get(&key).is_none_or(|old| candidate > *old) {
            latest.insert(key, candidate);
        }
    }
    for item in items.iter_mut() {
        if item.report.state != ReportState::Intact {
            continue;
        }
        let Ok(record) = &item.run.record else {
            continue;
        };
        let key = series_key(record);
        if latest.get(&key).is_some_and(|(_, id)| id != &item.run.id) {
            item.report.state = ReportState::Superseded;
        }
    }
}

/// Scan records and verify current artifact bytes without modifying anything.
pub fn inspect(root: &Path) -> Result<Vec<RunInspection>, Error> {
    let runs = scan(root)?;
    let mut items: Vec<_> = runs
        .into_iter()
        .map(|run| {
            let lifecycle = run.lifecycle();
            let report = report_for(&run);
            RunInspection {
                run,
                lifecycle,
                report,
            }
        })
        .collect();
    supersede_latest_usable(&mut items);
    Ok(items)
}

fn recorded_time(item: &RunInspection) -> i64 {
    item.run
        .record
        .as_ref()
        .map(|r| r.started_ms)
        .unwrap_or(i64::MIN)
}

fn protected_ids(items: &[RunInspection], max_run_report_bytes: u64) -> HashSet<String> {
    let mut protected = HashSet::new();
    let mut newest_by_series: HashMap<String, (i64, String)> = HashMap::new();
    for item in items {
        match item.lifecycle {
            Lifecycle::Running | Lifecycle::Unknown => {
                protected.insert(item.run.id.clone());
                continue;
            }
            Lifecycle::Interrupted | Lifecycle::Refused | Lifecycle::Finished => {}
        }
        // Oversized terminal trees are not protected merely for being newest
        // or intact: they already exceed the evidence budget. Live/unknown
        // records remain protected regardless because deleting active or
        // malformed evidence could hide the truth.
        let size_prunable = item.report.bytes > max_run_report_bytes;
        if item.report.state == ReportState::Intact && !size_prunable {
            protected.insert(item.run.id.clone());
        }
        if let Ok(record) = &item.run.record
            && !size_prunable
        {
            let key = series_key(record);
            let candidate = (record.started_ms, item.run.id.clone());
            if newest_by_series
                .get(&key)
                .is_none_or(|old| candidate > *old)
            {
                newest_by_series.insert(key, candidate);
            }
        }
    }
    protected.extend(newest_by_series.into_values().map(|(_, id)| id));
    protected
}

fn tree_contains_link(path: &Path) -> Result<bool, Error> {
    let mut stack = vec![path.to_path_buf()];
    let mut seen = 0_u64;
    while let Some(dir) = stack.pop() {
        seen = seen.saturating_add(1);
        if seen > REPORT_TREE_ENTRIES_CAP {
            return Ok(true);
        }
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let meta = std::fs::symlink_metadata(entry.path())?;
            if crate::paths::is_link(&meta) {
                return Ok(true);
            }
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Ok(false)
}

/// Explicitly prune old terminal evidence according to `policy`.
///
/// This is never invoked by scanning. Held locks, malformed records, the
/// newest run in each audit series, and the newest usable (intact) report in
/// each series are protected so retention cannot erase the report needed as a
/// delta input or make a live/failed current audit look clean. Terminal trees
/// above `max_run_report_bytes` forfeit that protection. Pruning deletes
/// whole evidence run directories, including their tool-owned `out` trees, in
/// oldest-first order. A directory containing a link is skipped rather than
/// recursively removed.
pub fn enforce_retention(root: &Path, policy: RetentionPolicy) -> Result<RetentionOutcome, Error> {
    let items = inspect(root)?;
    let scanned_runs = items.len();
    let bytes_before: u64 = items.iter().map(|i| i.report.bytes).sum();
    let protected = protected_ids(&items, policy.max_run_report_bytes);
    let mut candidates: Vec<_> = items
        .iter()
        .filter(|item| {
            !protected.contains(&item.run.id)
                && matches!(
                    item.lifecycle,
                    Lifecycle::Interrupted | Lifecycle::Refused | Lifecycle::Finished
                )
        })
        .collect();
    candidates.sort_by_key(|item| (recorded_time(item), item.run.id.clone()));
    let mut retained_runs = scanned_runs;
    let mut retained_bytes = bytes_before;
    let mut pruned = Vec::new();
    let mut skipped = Vec::new();
    for item in candidates {
        if retained_runs <= policy.max_runs && retained_bytes <= policy.max_report_bytes {
            break;
        }
        let dir = item.run.dir.clone();
        let id = item.run.id.clone();
        match super::probe_run(root, &id) {
            Ok(super::RunProbe::Held) => {
                skipped.push((id, "run lock is held".into()));
                continue;
            }
            Ok(super::RunProbe::Free | super::RunProbe::Missing) => {}
            Err(e) => {
                skipped.push((id, format!("lock probe failed: {e}")));
                continue;
            }
        }
        match tree_contains_link(&dir) {
            Ok(false) => {}
            Ok(true) => {
                skipped.push((
                    id,
                    "evidence tree contains a link or is too large to prune safely".into(),
                ));
                continue;
            }
            Err(e) => {
                skipped.push((id, format!("link check failed: {e}")));
                continue;
            }
        }
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {
                retained_runs = retained_runs.saturating_sub(1);
                retained_bytes = retained_bytes.saturating_sub(item.report.bytes);
                pruned.push(id);
            }
            Err(e) => skipped.push((id, format!("remove failed: {e}"))),
        }
    }
    Ok(RetentionOutcome {
        scanned_runs,
        retained_runs,
        pruned,
        skipped,
        report_bytes_before: bytes_before,
        report_bytes_after: retained_bytes,
        over_budget: retained_runs > policy.max_runs || retained_bytes > policy.max_report_bytes,
    })
}
