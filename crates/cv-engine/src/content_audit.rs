//! `boris-content-audit` subprocess adapter: locate and `--version` gate,
//! typed argv construction, no-follow path validation, cancellation, exit
//! classification, and artifact-completeness evidence. Audit semantics stay
//! in the pinned binary; this module only invokes it and describes what the
//! process did.

use crate::error::EngineError;
use crate::exit::ExitOutcome;
use crate::locate::{Locator, env_opt_in, sibling_checkout_dirs};
use crate::paths::{
    canonical_paths_overlap, collapse_lexically, normalize_system_aliases, publication_sibling,
    symlink_component,
};
use crate::proc::{CancelToken, boris_command, run_captured};
use cv_core::engine::EngineSource;
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;
use thiserror::Error;

pub const ENV_OVERRIDE: &str = "CV_CONTENT_AUDIT_BIN";
/// Opt-in for the sibling-checkout candidate (`1` enables it).
pub const ENV_SIBLING: &str = "CV_CONTENT_AUDIT_SIBLING";
const CHECKOUT: &str = "boris-content-audit";

pub const OUTPUT_MARKER: &str = ".boris-content-audit-output";
pub const OUTPUT_MARKER_BYTES: &[u8] = b"format=boris-content-audit\nschema_version=1\n";
pub const STAGE_SUFFIX: &str = ".boris-content-audit-stage";
pub const BACKUP_SUFFIX: &str = ".boris-content-audit-backup";

/// The one content-audit runtime identity pin (mirrors the corresponding
/// fields in `fixtures/MANIFEST.toml` `[content_audit]`). Acquisition-only
/// facts such as the repository and Zig compiler evidence stay in the
/// manifest, as they do for the migration lab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentAuditPin {
    /// Full commit `scripts/fetch-content-audit.sh` builds and passes to the
    /// upstream build as its explicit VCS provenance token.
    pub commit: &'static str,
    /// What `--version` prints.
    pub tool_id: &'static str,
    /// Upstream audit implementation version, without the tool-name prefix.
    pub implementation_version: &'static str,
    pub build_info_format: &'static str,
    pub build_info_schema_version: &'static str,
    /// Boris grammar release tag carried by schema-v2 report metadata.
    pub boris_grammar_pin: &'static str,
}

pub const PINNED: ContentAuditPin = ContentAuditPin {
    commit: "9dfec1a9cf3d359c83ef24306ffe40cc7a29a216",
    tool_id: "boris-content-audit/0.2.0",
    implementation_version: "0.2.0",
    build_info_format: "boris-content-audit-build-info",
    build_info_schema_version: "1",
    boris_grammar_pin: "v2026.11.0",
};

pub fn exe_name() -> String {
    format!("{CHECKOUT}{}", std::env::consts::EXE_SUFFIX)
}

/// The Boris search order with the audit tool's names:
/// `CV_CONTENT_AUDIT_BIN` → bundled → `PATH` → sibling checkout
/// (`CV_CONTENT_AUDIT_SIBLING=1` only).
pub fn locator_from_env(root: &Path) -> Locator {
    Locator::from_env_vars(ENV_OVERRIDE, sibling_dirs(root, env_opt_in(ENV_SIBLING)))
}

/// Every audit-tool path the locator probes, in order, with the source it
/// represents. Exposed for diagnostics; locating still happens only here.
pub fn candidates(locator: &Locator) -> Vec<(EngineSource, PathBuf)> {
    locator.candidates_named(&exe_name())
}

/// `<root>/../boris-content-audit/zig-out/bin`, only when opted in.
pub fn sibling_dirs(root: &Path, opt_in: bool) -> Vec<PathBuf> {
    sibling_checkout_dirs(root, CHECKOUT, opt_in)
}

/// Which audit binary a run uses, recorded once at gate time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentAuditIdentity {
    pub source: EngineSource,
    pub path: PathBuf,
    /// `--version` tool id after exact stdout-byte validation.
    pub tool_id: String,
    /// `--build-info` stdout when the binary reports it successfully. This is
    /// provenance evidence only: dirty/local builds may legitimately carry a
    /// short or suffixed revision, so it never participates in the gate.
    pub build_info_raw: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Dir,
    File,
}

impl InputKind {
    pub fn noun(self) -> &'static str {
        match self {
            Self::Dir => "directory",
            Self::File => "file",
        }
    }
}

/// Typed audit failures. `NotFound`, `OverrideMissing` and
/// `VersionMismatch` mean "no usable audit tool": callers disclose them and
/// keep running, as they do for an absent Boris.
#[derive(Debug, Error)]
pub enum AuditError {
    #[error("boris-content-audit not found (searched: {searched:?})")]
    NotFound { searched: Vec<PathBuf> },
    #[error("CV_CONTENT_AUDIT_BIN points at {0:?}, which is not an executable file")]
    OverrideMissing(PathBuf),
    #[error(
        "boris-content-audit version mismatch at {path:?} ({source_kind:?}): found {found:?}, pinned {expected}"
    )]
    VersionMismatch {
        path: PathBuf,
        source_kind: EngineSource,
        found: String,
        expected: &'static str,
    },
    #[error("{flag} must be an absolute path, got {}", path.display())]
    InputRelative { flag: &'static str, path: PathBuf },
    #[error("{flag} {path:?} {reason}")]
    InputInvalid {
        flag: &'static str,
        path: PathBuf,
        reason: &'static str,
    },
    #[error("{flag} {path:?}: {source}")]
    InputPath {
        flag: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{flag} {path:?} is not a {}", expected.noun())]
    InputKind {
        flag: &'static str,
        path: PathBuf,
        expected: InputKind,
    },
    #[error("{flag} {input:?} contains symlink component {component:?}")]
    InputSymlink {
        flag: &'static str,
        input: PathBuf,
        component: PathBuf,
    },
    #[error("--out {path:?} {reason}")]
    OutPath { path: PathBuf, reason: String },
    #[error("--out {out:?} output lane {protected:?} overlaps the content root {content:?}")]
    Overlap {
        content: PathBuf,
        out: PathBuf,
        protected: PathBuf,
    },
    #[error(
        "root-input workspaces are unsupported: --content-root {path:?} does not name a directory below --root"
    )]
    UnsupportedWorkspace { path: PathBuf },
    #[error("--content-root {path:?} {reason}")]
    ContentRoot { path: PathBuf, reason: &'static str },
    #[error("{flag} value {value:?} {reason}")]
    ScalarValue {
        flag: &'static str,
        value: String,
        reason: &'static str,
    },
    #[error(transparent)]
    Engine(#[from] EngineError),
}

/// First existing candidate, with the audit tool's own absence errors.
pub fn find(loc: &Locator) -> Result<(EngineSource, PathBuf), AuditError> {
    loc.find_named(&exe_name()).map_err(|e| match e {
        EngineError::OverrideMissing(p) => AuditError::OverrideMissing(p),
        EngineError::NotFound { searched } => AuditError::NotFound { searched },
        other => AuditError::Engine(other),
    })
}

pub fn locate(
    loc: &Locator,
    cwd: &Path,
    pin: ContentAuditPin,
) -> Result<ContentAuditIdentity, AuditError> {
    let (source, path) = find(loc)?;
    gate(source, &path, cwd, pin)
}

/// `--version` must exit 0 and print exactly `pin.tool_id`. Like the Boris
/// gate this is anti-accident, not a security boundary. `--build-info` is
/// probed only as evidence after the version gate: its revision spelling is
/// packaging-dependent and never decides usability.
pub fn gate(
    source: EngineSource,
    path: &Path,
    cwd: &Path,
    pin: ContentAuditPin,
) -> Result<ContentAuditIdentity, AuditError> {
    let never = CancelToken::new();
    let mut cmd = boris_command(path, cwd);
    cmd.arg("--version");
    let out = run_captured(cmd, None, &never)?;
    if !matches!(out.outcome, ExitOutcome::Exited { code: 0 }) {
        return Err(EngineError::Abnormal(out.outcome).into());
    }
    // The pinned upstream source writes the id through a line writer that
    // appends LF, so the exact stdout contract is one LF-terminated line. A
    // first-line/trimmed comparison would accept whitespace, extra lines,
    // CRLF output, or invalid bytes that are not the pinned tool's output.
    let mut expected_stdout = pin.tool_id.as_bytes().to_vec();
    expected_stdout.push(b'\n');
    if out.stdout != expected_stdout {
        let found = String::from_utf8_lossy(&out.stdout);
        let found = found.strip_suffix('\n').unwrap_or(&found).to_string();
        return Err(AuditError::VersionMismatch {
            path: path.to_path_buf(),
            source_kind: source,
            found,
            expected: pin.tool_id,
        });
    }
    let found = pin.tool_id.to_string();

    let mut build_info = boris_command(path, cwd);
    build_info.arg("--build-info");
    let build_info_raw = run_captured(build_info, None, &never)
        .ok()
        .filter(|out| matches!(out.outcome, ExitOutcome::Exited { code: 0 }))
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|raw| !raw.is_empty());

    Ok(ContentAuditIdentity {
        source,
        path: path.to_path_buf(),
        tool_id: found,
        build_info_raw,
    })
}

/// The audit mode. Poetry is the only mode exposed by the pinned tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditMode {
    Poetry,
}

impl AuditMode {
    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Poetry => "poetry",
        }
    }
}

/// The source page family selected for the run. Boris never mixes page
/// families in one compile, so the caller must choose explicitly rather than
/// letting a textile or cooklang workspace masquerade as an empty Markdown
/// population.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageFamily {
    /// `.md` and `.mdx` pages. This is upstream's default, but it is never
    /// implicit at this adapter boundary.
    Markdown,
    /// Lowercase `.textile` pages only (`--textile`).
    Textile,
    /// Lowercase `.cook` pages only (`--cooklang`).
    Cooklang,
}

impl PageFamily {
    pub fn cli_flag(self) -> Option<&'static str> {
        match self {
            Self::Markdown => None,
            Self::Textile => Some("--textile"),
            Self::Cooklang => Some("--cooklang"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditFormat {
    Json,
    Markdown,
    Html,
    All,
}

impl AuditFormat {
    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Markdown => "markdown",
            Self::Html => "html",
            Self::All => "all",
        }
    }

    pub fn includes_json(self) -> bool {
        matches!(self, Self::Json | Self::All)
    }

    pub fn includes_markdown(self) -> bool {
        matches!(self, Self::Markdown | Self::All)
    }

    pub fn includes_html(self) -> bool {
        matches!(self, Self::Html | Self::All)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FailOn {
    None,
    Structural,
    Policy,
}

impl FailOn {
    pub fn cli_name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Structural => "structural",
            Self::Policy => "policy",
        }
    }
}

/// One audit invocation. Every field is typed; there is no free-form argv
/// escape hatch. `root`, `out`, `policy`, and `previous_report` must be
/// absolute paths. `out` is caller-chosen evidence storage: this adapter
/// deliberately does not know or ratify any `.cv` layout.
#[derive(Debug, Clone)]
pub struct AuditRun {
    pub mode: AuditMode,
    pub root: PathBuf,
    /// Workspace-relative named content directory (`content`, not `.`).
    pub content_root: PathBuf,
    /// Explicit absolute output directory selected by the caller.
    pub out: PathBuf,
    pub policy: Option<PathBuf>,
    pub previous_report: Option<PathBuf>,
    /// Repeatable collection filters in caller-supplied argv order.
    pub collections: Vec<String>,
    pub format: AuditFormat,
    pub fail_on: FailOn,
    pub quiet: bool,
    /// Explicit source revision evidence. The adapter never derives one from
    /// the host or repository.
    pub revision: Option<String>,
    pub page_family: PageFamily,
}

/// A validated run: no-follow-checked paths and the exact argv after the
/// binary. `content` is the absolute content directory; `content_root` stays
/// relative for the upstream CLI spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedAuditRun {
    pub mode: AuditMode,
    pub root: PathBuf,
    pub content_root: PathBuf,
    pub content: PathBuf,
    pub out: PathBuf,
    pub policy: Option<PathBuf>,
    pub previous_report: Option<PathBuf>,
    pub collections: Vec<String>,
    pub format: AuditFormat,
    pub fail_on: FailOn,
    pub quiet: bool,
    pub revision: Option<String>,
    pub page_family: PageFamily,
    pub argv: Vec<OsString>,
    /// The deepest existing ancestor of an absent `out` (no-follow spelling);
    /// the parent of an existing `out`, which the tool may rename or replace.
    pub cwd: PathBuf,
}

impl PreparedAuditRun {
    /// Artifact paths required for complete evidence at this format, in
    /// deterministic order. The ownership marker is required for every
    /// format; JSON, Markdown, and HTML add their own files.
    pub fn expected_artifacts(&self) -> Vec<PathBuf> {
        expected_artifacts(&self.out, self.format)
    }
}

impl AuditRun {
    /// Check typed values and every spelling no-follow. Symlinked inputs and
    /// outputs are refused in their validated spelling — never canonicalized
    /// away — with only the root-level `/tmp`, `/var`, `/etc` system-alias
    /// normalization established by the migration-lab adapter. The audit
    /// binary re-checks at run time; this preflight is the adapter's typed
    /// early copy of that boundary, not a semantic reimplementation.
    pub fn prepare(&self) -> Result<PreparedAuditRun, AuditError> {
        for collection in &self.collections {
            validate_scalar("--collection", collection)?;
        }
        if let Some(revision) = &self.revision {
            validate_scalar("--revision", revision)?;
        }

        let root = validate_input_spelling("--root", &self.root, InputKind::Dir)?;
        let content_root = validate_content_root(&self.content_root)?;
        let content =
            validate_input_spelling("--content-root", &root.join(&content_root), InputKind::Dir)?;
        let policy = self
            .policy
            .as_deref()
            .map(|p| validate_input_spelling("--policy", p, InputKind::File))
            .transpose()?;
        let previous_report = self
            .previous_report
            .as_deref()
            .map(|p| validate_input_spelling("--previous-report", p, InputKind::File))
            .transpose()?;
        let (out, cwd) = validate_out(&self.out)?;

        for protected in [
            out.clone(),
            publication_sibling(&out, STAGE_SUFFIX),
            publication_sibling(&out, BACKUP_SUFFIX),
        ] {
            let overlaps = canonical_paths_overlap(&protected, &content).map_err(|e| {
                AuditError::OutPath {
                    path: protected.clone(),
                    reason: format!(
                        "cannot resolve filesystem-alias overlap evidence against the content root: {e}"
                    ),
                }
            })?;
            if overlaps {
                return Err(AuditError::Overlap {
                    content,
                    out,
                    protected,
                });
            }
        }

        let mut argv = vec![
            flag_value("--mode", OsStr::new(self.mode.cli_name())),
            flag_value("--root", root.as_os_str()),
            flag_value("--content-root", content_root.as_os_str()),
        ];
        if let Some(flag) = self.page_family.cli_flag() {
            argv.push(OsString::from(flag));
        }
        argv.push(flag_value("--out", out.as_os_str()));
        if let Some(policy) = &policy {
            argv.push(flag_value("--policy", policy.as_os_str()));
        }
        if let Some(previous_report) = &previous_report {
            argv.push(flag_value("--previous-report", previous_report.as_os_str()));
        }
        for collection in &self.collections {
            argv.push(flag_value("--collection", OsStr::new(collection)));
        }
        argv.push(flag_value("--format", OsStr::new(self.format.cli_name())));
        if self.quiet {
            argv.push(OsString::from("--quiet"));
        }
        argv.push(flag_value("--fail-on", OsStr::new(self.fail_on.cli_name())));
        if let Some(revision) = &self.revision {
            argv.push(flag_value("--revision", OsStr::new(revision)));
        }

        Ok(PreparedAuditRun {
            mode: self.mode,
            root,
            content_root,
            content,
            out,
            policy,
            previous_report,
            collections: self.collections.clone(),
            format: self.format,
            fail_on: self.fail_on,
            quiet: self.quiet,
            revision: self.revision.clone(),
            page_family: self.page_family,
            argv,
            cwd,
        })
    }
}

/// The audit's process-exit classes at the pin. `0` and `1` both mean the
/// audit completed; they differ only in whether the selected `--fail-on`
/// class had findings. Unknown codes, signals, and crash statuses are system
/// failures, never audit verdicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditExit {
    CompletedNoSelectedFindings,
    CompletedWithSelectedFindings,
    UsageError,
    IoOrOwnershipError,
    ContractInputError,
    SystemFailure,
}

impl AuditExit {
    /// `None` only for our own process-tree kill; cancellation is reported
    /// as `EngineError::Cancelled` before this classification is consumed.
    pub fn from_outcome(outcome: ExitOutcome) -> Option<Self> {
        match outcome {
            ExitOutcome::Exited { code: 0 } => Some(Self::CompletedNoSelectedFindings),
            ExitOutcome::Exited { code: 1 } => Some(Self::CompletedWithSelectedFindings),
            ExitOutcome::Exited { code: 2 } => Some(Self::UsageError),
            ExitOutcome::Exited { code: 3 } => Some(Self::IoOrOwnershipError),
            ExitOutcome::Exited { code: 4 } => Some(Self::ContractInputError),
            ExitOutcome::Exited { .. } | ExitOutcome::Signaled { .. } => Some(Self::SystemFailure),
            ExitOutcome::Killed => None,
        }
    }

    pub fn completed(self) -> bool {
        matches!(
            self,
            Self::CompletedNoSelectedFindings | Self::CompletedWithSelectedFindings
        )
    }
}

/// Artifact evidence after the process exits. `NotEvidence` is used for
/// usage, I/O/ownership, contract-input, unknown, signal, and crash endings:
/// even a complete pre-existing tree was not produced by that run. `Complete`
/// is possible only after exit 0 or 1 and requires every artifact selected by
/// the format to be a non-empty regular file, the ownership marker to carry
/// exact bytes, and the output publication plus artifact identities to prove
/// the tree was produced by this run rather than merely left behind by an
/// earlier one. In `Incomplete`, `unproven` names structurally valid files
/// whose current-run production evidence is absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditArtifacts {
    Complete {
        paths: Vec<PathBuf>,
    },
    Incomplete {
        expected: Vec<PathBuf>,
        present: Vec<PathBuf>,
        missing: Vec<PathBuf>,
        invalid: Vec<PathBuf>,
        unproven: Vec<PathBuf>,
    },
    NotEvidence,
}

/// A finished process. `stderr_bytes` is raw diagnostic evidence up to the
/// engine capture bound; the adapter never branches on stderr prose.
#[derive(Debug, Clone)]
pub struct AuditOutput {
    pub run: PreparedAuditRun,
    pub outcome: ExitOutcome,
    pub process_exit: AuditExit,
    pub artifacts: AuditArtifacts,
    pub stdout: String,
    pub stderr: String,
    pub stderr_bytes: Vec<u8>,
    pub duration_ms: u64,
}

impl AuditOutput {
    /// Artifact paths a caller may treat as this run's evidence. Any other
    /// state — including exit 0/1 with an incomplete tree — returns `None`.
    pub fn complete_evidence_paths(&self) -> Option<&[PathBuf]> {
        if !self.process_exit.completed() {
            return None;
        }
        match &self.artifacts {
            AuditArtifacts::Complete { paths } => Some(paths),
            AuditArtifacts::Incomplete { .. } | AuditArtifacts::NotEvidence => None,
        }
    }

    /// Unknown process endings and incomplete post-completion artifact trees
    /// are system/evidence failures, not audit findings and not clean runs.
    pub fn system_or_evidence_failure(&self) -> bool {
        matches!(self.process_exit, AuditExit::SystemFailure)
            || matches!(self.artifacts, AuditArtifacts::Incomplete { .. })
    }
}

/// Validate, spawn, and wait. Cancellation kills the audit process tree and
/// returns `Engine(Cancelled)` before any spawn for a pre-cancelled token.
pub fn run(
    audit: &ContentAuditIdentity,
    run: &AuditRun,
    cancel: &CancelToken,
) -> Result<AuditOutput, AuditError> {
    let prepared = run.prepare()?;
    let expected = prepared.expected_artifacts();
    let before = PublicationBefore::capture(&prepared.out, &expected);
    let mut cmd = boris_command(&audit.path, &prepared.cwd);
    cmd.args(&prepared.argv);
    let started = Instant::now();
    let captured = run_captured(cmd, None, cancel)?;
    let process_exit = AuditExit::from_outcome(captured.outcome).ok_or(EngineError::Cancelled)?;
    let artifacts = if process_exit.completed() {
        inspect_run_artifacts(&prepared.out, &expected, &before)
    } else {
        AuditArtifacts::NotEvidence
    };
    let stderr = String::from_utf8_lossy(&captured.stderr).into_owned();
    Ok(AuditOutput {
        run: prepared,
        outcome: captured.outcome,
        process_exit,
        artifacts,
        stdout: String::from_utf8_lossy(&captured.stdout).into_owned(),
        stderr,
        stderr_bytes: captured.stderr,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

fn validate_scalar(flag: &'static str, value: &str) -> Result<(), AuditError> {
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
fn validate_input_spelling(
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
fn validate_content_root(raw: &Path) -> Result<PathBuf, AuditError> {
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

fn flag_value(flag: &str, value: &OsStr) -> OsString {
    let mut s = OsString::from(flag);
    s.push("=");
    s.push(value);
    s
}

/// Validate the caller-selected absolute output spelling without following
/// symlinks. Returns `(out, cwd)`: the deepest existing ancestor for an
/// absent output, or the existing output's parent so the child never starts
/// inside the tree the audit may rename or replace.
fn validate_out(out: &Path) -> Result<(PathBuf, PathBuf), AuditError> {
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

fn expected_artifacts(out: &Path, format: AuditFormat) -> Vec<PathBuf> {
    let mut paths = vec![out.join(OUTPUT_MARKER)];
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
enum OutputPublicationState {
    Absent,
    Directory((u64, u64)),
    Other,
    Unproven,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactState {
    Absent,
    File((u64, u64)),
    Other,
    Unproven,
}

#[derive(Debug, Clone)]
struct PublicationBefore {
    output: OutputPublicationState,
    artifacts: Vec<ArtifactState>,
}

impl PublicationBefore {
    fn capture(out: &Path, expected: &[PathBuf]) -> Self {
        Self {
            output: output_publication_state(out),
            artifacts: expected.iter().map(|p| artifact_state(p)).collect(),
        }
    }
}

fn output_publication_state(path: &Path) -> OutputPublicationState {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => crate::file_identity::identity(path)
            .map(OutputPublicationState::Directory)
            .unwrap_or(OutputPublicationState::Unproven),
        Ok(_) => OutputPublicationState::Other,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => OutputPublicationState::Absent,
        Err(_) => OutputPublicationState::Unproven,
    }
}

fn artifact_state(path: &Path) -> ArtifactState {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => crate::file_identity::identity(path)
            .map(ArtifactState::File)
            .unwrap_or(ArtifactState::Unproven),
        Ok(_) => ArtifactState::Other,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ArtifactState::Absent,
        Err(_) => ArtifactState::Unproven,
    }
}

/// The pinned upstream writes into a sibling stage and publishes by renaming
/// that stage over the output lane. Consequently a pre-existing output
/// directory must have a different post-run identity, while an absent output
/// may become any directory. Equality of a directory inode is evidence that
/// no publication happened; bytes and mtimes are not used as freshness proof.
fn publication_proven(before: OutputPublicationState, after: OutputPublicationState) -> bool {
    match (before, after) {
        (OutputPublicationState::Absent, OutputPublicationState::Directory(_)) => true,
        (OutputPublicationState::Directory(before), OutputPublicationState::Directory(after)) => {
            before != after
        }
        _ => false,
    }
}

fn artifact_proven_current(before: &ArtifactState, path: &Path) -> bool {
    let ArtifactState::File(after) = artifact_state(path) else {
        return false;
    };
    match before {
        ArtifactState::Absent | ArtifactState::Other => true,
        ArtifactState::File(before) => *before != after,
        ArtifactState::Unproven => false,
    }
}

fn unproven_artifacts(
    present: &[PathBuf],
    expected: &[PathBuf],
    before: &PublicationBefore,
    published: bool,
) -> Vec<PathBuf> {
    present
        .iter()
        .filter_map(|path| {
            let Some(index) = expected.iter().position(|candidate| candidate == path) else {
                return Some(path.clone());
            };
            let Some(before_artifact) = before.artifacts.get(index) else {
                return Some(path.clone());
            };
            if published && artifact_proven_current(before_artifact, path) {
                None
            } else {
                Some(path.clone())
            }
        })
        .collect()
}

fn inspect_run_artifacts(
    out: &Path,
    expected: &[PathBuf],
    before: &PublicationBefore,
) -> AuditArtifacts {
    let (present, missing, invalid) = match inspect_artifacts(expected) {
        AuditArtifacts::Complete { paths } => (paths, Vec::new(), Vec::new()),
        AuditArtifacts::Incomplete {
            present,
            missing,
            invalid,
            ..
        } => (present, missing, invalid),
        AuditArtifacts::NotEvidence => unreachable!("artifact inspection has no process state"),
    };
    let published = publication_proven(before.output, output_publication_state(out));
    let unproven = unproven_artifacts(&present, expected, before, published);
    if missing.is_empty() && invalid.is_empty() && unproven.is_empty() {
        AuditArtifacts::Complete { paths: present }
    } else {
        AuditArtifacts::Incomplete {
            expected: expected.to_vec(),
            present,
            missing,
            invalid,
            unproven,
        }
    }
}

fn inspect_artifacts(expected: &[PathBuf]) -> AuditArtifacts {
    let mut present = Vec::new();
    let mut missing = Vec::new();
    let mut invalid = Vec::new();
    for path in expected {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_file() => {
                let valid_marker = path.file_name().is_some_and(|n| n == OUTPUT_MARKER);
                if meta.len() == 0 || (valid_marker && !marker_bytes_valid(path, &meta)) {
                    invalid.push(path.clone());
                } else {
                    present.push(path.clone());
                }
            }
            Ok(_) => invalid.push(path.clone()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing.push(path.clone()),
            Err(_) => invalid.push(path.clone()),
        }
    }
    if missing.is_empty() && invalid.is_empty() {
        AuditArtifacts::Complete {
            paths: expected.to_vec(),
        }
    } else {
        AuditArtifacts::Incomplete {
            expected: expected.to_vec(),
            present,
            missing,
            invalid,
            unproven: Vec::new(),
        }
    }
}

fn marker_bytes_valid(path: &Path, meta: &std::fs::Metadata) -> bool {
    meta.len() == OUTPUT_MARKER_BYTES.len() as u64
        && std::fs::read(path).is_ok_and(|bytes| bytes == OUTPUT_MARKER_BYTES)
}

#[cfg(test)]
mod tests;
