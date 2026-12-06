use super::*;

pub(super) fn validate_mode_inputs(
    mode: AuditMode,
    has_policy: bool,
    has_previous_report: bool,
    has_rule_pack: bool,
    collections: &[String],
    page_family: PageFamily,
) -> Result<(), AuditError> {
    let invalid = |flag: &'static str, reason: &'static str| AuditError::ModeInput {
        flag,
        mode: mode.cli_name(),
        reason,
    };
    match mode {
        AuditMode::Poetry => {
            if has_rule_pack {
                return Err(invalid("--rules", "rule packs belong to generic mode"));
            }
        }
        AuditMode::Generic => {
            if !has_rule_pack {
                return Err(invalid("--rules", "generic mode requires a rule pack"));
            }
            if has_policy {
                return Err(invalid("--policy", "policy belongs to poetry mode"));
            }
            if has_previous_report {
                return Err(invalid(
                    "--previous-report",
                    "poetry report deltas belong to poetry mode",
                ));
            }
            if !collections.is_empty() {
                return Err(invalid(
                    "--collection",
                    "collection filters belong to poetry mode",
                ));
            }
            if page_family != PageFamily::Markdown {
                return Err(invalid(
                    "--textile/--cooklang",
                    "generic mode audits the Markdown family at this pin",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn validate_scalar(flag: &'static str, value: &str) -> Result<(), AuditError> {
    if value.is_empty() {
        return Err(AuditError::ScalarValue {
            flag,
            value: value.into(),
            reason: "must not be empty",
        });
    }
    if value.contains('\0') {
        return Err(AuditError::ScalarValue {
            flag,
            value: value.into(),
            reason: "must not contain NUL",
        });
    }
    Ok(())
}

/// Validate one absolute input spelling and return it after lexical/system-
/// alias normalization. No symlink is followed except the narrow platform
/// alias documented on `normalize_system_aliases`.
pub(super) fn validate_input_spelling(
    flag: &'static str,
    path: &Path,
    expected: InputKind,
) -> Result<PathBuf, AuditError> {
    if !path.is_absolute() {
        return Err(AuditError::InputRelative {
            flag,
            path: path.to_path_buf(),
        });
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(AuditError::InputInvalid {
            flag,
            path: path.to_path_buf(),
            reason: "must not contain `..`",
        });
    }
    let spelling = normalize_system_aliases(&collapse_lexically(path));
    if let Some(component) = symlink_component(&spelling) {
        return Err(AuditError::InputSymlink {
            flag,
            input: path.to_path_buf(),
            component,
        });
    }
    let meta = std::fs::symlink_metadata(&spelling).map_err(|source| AuditError::InputPath {
        flag,
        path: path.to_path_buf(),
        source,
    })?;
    let kind_ok = match expected {
        InputKind::Dir => meta.is_dir(),
        InputKind::File => meta.is_file(),
    };
    if !kind_ok {
        return Err(AuditError::InputKind {
            flag,
            path: spelling,
            expected,
        });
    }
    Ok(spelling)
}

/// Validate and normalize the relative content-root spelling once. `.` and
/// `./` mean a root-input workspace and get their own typed refusal; leading
/// or interior `.` components, absolute spellings, and parent traversal are
/// invalid rather than silently flattened. Duplicate separators and trailing
/// separators are normalized by reconstructing from normal components.
pub(super) fn validate_content_root(raw: &Path) -> Result<PathBuf, AuditError> {
    let mut parts = Vec::new();
    let mut saw_cur_dir = false;
    for component in raw.components() {
        match component {
            Component::Normal(name) => parts.push(name),
            Component::CurDir => saw_cur_dir = true,
            Component::ParentDir => {
                return Err(AuditError::ContentRoot {
                    path: raw.to_path_buf(),
                    reason: "must not contain parent traversal",
                });
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(AuditError::ContentRoot {
                    path: raw.to_path_buf(),
                    reason: "must be relative to --root",
                });
            }
        }
    }
    // `Path::components` normalizes interior and trailing `.` away, while
    // the audit CLI treats `./...` as a distinct forbidden spelling. Inspect
    // separator-delimited text as well so canonicalization cannot smuggle a
    // root-input or non-canonical spelling through the typed boundary.
    let lossy = raw.as_os_str().to_string_lossy();
    let explicit_cur_dir = if cfg!(windows) {
        lossy.split(['/', '\\']).any(|part| part == ".")
    } else {
        lossy.split('/').any(|part| part == ".")
    };
    if parts.is_empty() {
        return Err(AuditError::UnsupportedWorkspace {
            path: raw.to_path_buf(),
        });
    }
    if saw_cur_dir || explicit_cur_dir {
        return Err(AuditError::ContentRoot {
            path: raw.to_path_buf(),
            reason: "must be a canonical named relative directory without `.` components",
        });
    }
    let mut normalized = PathBuf::new();
    for part in parts {
        normalized.push(part);
    }
    Ok(normalized)
}

pub(super) fn flag_value(flag: &str, value: &OsStr) -> OsString {
    let mut s = OsString::from(flag);
    s.push("=");
    s.push(value);
    s
}

/// Validate the caller-selected absolute output spelling without following
/// symlinks. Returns `(out, cwd)`: the deepest existing ancestor for an
/// absent output, or the existing output's parent so the child never starts
/// inside the tree the audit may rename or replace.
pub(super) fn validate_out(out: &Path) -> Result<(PathBuf, PathBuf), AuditError> {
    let refuse = |reason: String| AuditError::OutPath {
        path: out.to_path_buf(),
        reason,
    };
    if !out.is_absolute() {
        return Err(refuse("must be an absolute path".into()));
    }
    if out.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(refuse("must not contain `..`".into()));
    }
    let spelling = normalize_system_aliases(&collapse_lexically(out));
    if spelling.file_name().is_none() {
        return Err(refuse("is a filesystem root".into()));
    }
    if let Some(component) = symlink_component(&spelling) {
        return Err(refuse(format!(
            "contains symlink component {component:?}; the run was not started"
        )));
    }
    for sibling in [
        publication_sibling(&spelling, STAGE_SUFFIX),
        publication_sibling(&spelling, BACKUP_SUFFIX),
    ] {
        if let Some(component) = symlink_component(&sibling) {
            return Err(refuse(format!(
                "output sibling {sibling:?} contains symlink component {component:?}; the run was not started"
            )));
        }
    }

    let mut existing = spelling.clone();
    let mut missing = Vec::new();
    let meta = loop {
        match std::fs::symlink_metadata(&existing) {
            Ok(meta) => break meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
                    return Err(refuse("has no existing ancestor".into()));
                };
                missing.push(name.to_os_string());
                existing = parent.to_path_buf();
            }
            Err(e) => return Err(refuse(e.to_string())),
        }
    };
    if !meta.is_dir() {
        return Err(refuse(format!("{existing:?} is not a directory")));
    }
    let cwd = if missing.is_empty() {
        spelling
            .parent()
            .ok_or_else(|| refuse("is a filesystem root".into()))?
            .to_path_buf()
    } else {
        existing
    };
    Ok((spelling, cwd))
}

pub(super) fn expected_artifacts(
    out: &Path,
    mode: AuditMode,
    format: AuditFormat,
    with_baseline: bool,
) -> Vec<PathBuf> {
    let mut paths = vec![out.join(OUTPUT_MARKER)];
    if mode == AuditMode::Generic {
        paths.push(out.join("findings.v1.json"));
        if with_baseline {
            paths.push(out.join("baseline.v1.json"));
        }
        return paths;
    }
    if format.includes_json() {
        paths.push(out.join("report.json"));
        paths.push(out.join("report.v2.json"));
    }
    if format.includes_markdown() {
        paths.push(out.join("REPORT.md"));
    }
    if format.includes_html() {
        let site = out.join("site");
        for rel in [
            "index.html",
            "coverage.html",
            "density.html",
            "alignment.html",
            "exceptions.html",
            "changes.html",
            "audit.css",
        ] {
            paths.push(site.join(rel));
        }
    }
    paths
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputPathState {
    Absent,
    Directory((u64, u64)),
    Other,
    IdentityUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactState {
    Absent,
    File((u64, u64)),
    Other,
    IdentityUnknown,
}

#[derive(Debug, Clone)]
pub(super) struct PreRunPublicationSnapshot {
    output: OutputPathState,
    artifacts: Vec<ArtifactState>,
}

impl PreRunPublicationSnapshot {
    pub(super) fn capture(out: &Path, expected: &[PathBuf]) -> Self {
        Self {
            output: output_path_state(out),
            artifacts: expected.iter().map(|p| artifact_state(p)).collect(),
        }
    }
}

fn output_path_state(path: &Path) -> OutputPathState {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => crate::file_identity::identity(path)
            .map(OutputPathState::Directory)
            .unwrap_or(OutputPathState::IdentityUnknown),
        Ok(_) => OutputPathState::Other,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => OutputPathState::Absent,
        Err(_) => OutputPathState::IdentityUnknown,
    }
}

fn artifact_state(path: &Path) -> ArtifactState {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => crate::file_identity::identity(path)
            .map(ArtifactState::File)
            .unwrap_or(ArtifactState::IdentityUnknown),
        Ok(_) => ArtifactState::Other,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ArtifactState::Absent,
        Err(_) => ArtifactState::IdentityUnknown,
    }
}

fn output_path_transition(before: OutputPathState, after: OutputPathState) -> OutputPathTransition {
    match (before, after) {
        (OutputPathState::Absent, OutputPathState::Directory(_)) => {
            OutputPathTransition::AbsentToDirectory
        }
        (OutputPathState::Directory(before), OutputPathState::Directory(after)) => {
            if before == after {
                OutputPathTransition::DirectoryIdentityUnchanged
            } else {
                OutputPathTransition::DirectoryIdentityChanged
            }
        }
        (OutputPathState::IdentityUnknown, _) | (_, OutputPathState::IdentityUnknown) => {
            OutputPathTransition::IdentityUnknown
        }
        _ => OutputPathTransition::Other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SamePathIdentity {
    NoPreexistingFile,
    DifferentFilesystemObject,
    SameFilesystemObject,
    IdentityUnknown,
}

fn compare_artifact_identity(before: &ArtifactState, path: &Path) -> SamePathIdentity {
    match before {
        ArtifactState::Absent | ArtifactState::Other => SamePathIdentity::NoPreexistingFile,
        ArtifactState::IdentityUnknown => SamePathIdentity::IdentityUnknown,
        ArtifactState::File(before_identity) => match artifact_state(path) {
            ArtifactState::File(after_identity) if after_identity == *before_identity => {
                SamePathIdentity::SameFilesystemObject
            }
            ArtifactState::File(_) => SamePathIdentity::DifferentFilesystemObject,
            ArtifactState::Absent | ArtifactState::Other | ArtifactState::IdentityUnknown => {
                SamePathIdentity::IdentityUnknown
            }
        },
    }
}

fn artifact_identity_findings(
    present: &[PathBuf],
    expected: &[PathBuf],
    before: &PreRunPublicationSnapshot,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut same_object_at_path = Vec::new();
    let mut identity_unknown = Vec::new();
    for path in present {
        let comparison = expected
            .iter()
            .position(|candidate| candidate == path)
            .and_then(|index| before.artifacts.get(index))
            .map(|before_artifact| compare_artifact_identity(before_artifact, path))
            .unwrap_or(SamePathIdentity::IdentityUnknown);
        match comparison {
            SamePathIdentity::NoPreexistingFile | SamePathIdentity::DifferentFilesystemObject => {}
            SamePathIdentity::SameFilesystemObject => same_object_at_path.push(path.clone()),
            SamePathIdentity::IdentityUnknown => identity_unknown.push(path.clone()),
        }
    }
    (same_object_at_path, identity_unknown)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ArtifactScan {
    pub(super) present: Vec<PathBuf>,
    pub(super) missing: Vec<PathBuf>,
    pub(super) invalid: Vec<PathBuf>,
}

pub(super) fn inspect_run_artifacts(
    out: &Path,
    expected: &[PathBuf],
    before: &PreRunPublicationSnapshot,
) -> AuditArtifactEvidence {
    let scan = scan_artifacts(expected);
    let output_transition = output_path_transition(before.output, output_path_state(out));
    let (same_object_at_path, identity_unknown) =
        artifact_identity_findings(&scan.present, expected, before);
    // `AbsentToDirectory` is deliberately only shape consistency. A hidden
    // pre-assembled tree renamed into an absent output is indistinguishable
    // from a compliant first publication without upstream run-bound evidence
    // or trusted isolation, and this adapter must not claim otherwise.
    let consistent = scan.missing.is_empty()
        && scan.invalid.is_empty()
        && same_object_at_path.is_empty()
        && identity_unknown.is_empty()
        && output_transition.consistent_with_pinned_publication();
    if consistent {
        AuditArtifactEvidence::ConsistentWithPinnedPublication {
            paths: scan.present,
            output_transition,
        }
    } else {
        AuditArtifactEvidence::InconsistentWithPinnedPublication {
            expected: expected.to_vec(),
            present: scan.present,
            missing: scan.missing,
            invalid: scan.invalid,
            same_object_at_path,
            identity_unknown,
            output_transition,
        }
    }
}

pub(super) fn scan_artifacts(expected: &[PathBuf]) -> ArtifactScan {
    let mut scan = ArtifactScan {
        present: Vec::new(),
        missing: Vec::new(),
        invalid: Vec::new(),
    };
    for path in expected {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_file() => {
                let valid_marker = path.file_name().is_some_and(|n| n == OUTPUT_MARKER);
                if meta.len() == 0 || (valid_marker && !marker_bytes_valid(path, &meta)) {
                    scan.invalid.push(path.clone());
                } else {
                    scan.present.push(path.clone());
                }
            }
            Ok(_) => scan.invalid.push(path.clone()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => scan.missing.push(path.clone()),
            Err(_) => scan.invalid.push(path.clone()),
        }
    }
    scan
}

fn marker_bytes_valid(path: &Path, meta: &std::fs::Metadata) -> bool {
    meta.len() == OUTPUT_MARKER_BYTES.len() as u64
        && std::fs::read(path).is_ok_and(|bytes| bytes == OUTPUT_MARKER_BYTES)
}
