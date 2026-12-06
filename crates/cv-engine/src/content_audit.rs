//! `boris-content-audit` subprocess adapter: locate and `--version` gate,
//! typed argv construction, no-follow path validation, cancellation, exit
//! classification, and bounded artifact evidence. Audit semantics stay in
//! the pinned binary; this module only invokes it, observes process/output
//! state, and never decodes report payloads.
//!
//! Artifact evidence is publication-shape consistency, never causal
//! provenance. The exact boundary — including hidden pre-assembled trees,
//! byte-copied stale output, and external mutation — is documented on
//! [`AuditArtifactEvidence`].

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
mod artifacts;

#[cfg(test)]
use artifacts::scan_artifacts;
use artifacts::{
    PreRunPublicationSnapshot, expected_artifacts, flag_value, inspect_run_artifacts,
    validate_content_root, validate_input_spelling, validate_mode_inputs, validate_out,
    validate_scalar,
};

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
    commit: "b71ebd348cd41b7dbd017f3cdc8e911cd3ef6ee3",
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
    #[error("{flag} is not valid for --mode={mode}: {reason}")]
    ModeInput {
        flag: &'static str,
        mode: &'static str,
        reason: &'static str,
    },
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
    let never = CancelToken::new();
    locate_with_cancel(loc, cwd, pin, &never)
}

pub fn locate_with_cancel(
    loc: &Locator,
    cwd: &Path,
    pin: ContentAuditPin,
    cancel: &CancelToken,
) -> Result<ContentAuditIdentity, AuditError> {
    let (source, path) = find(loc)?;
    gate_with_cancel(source, &path, cwd, pin, cancel)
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
    gate_with_cancel(source, path, cwd, pin, &never)
}

pub fn gate_with_cancel(
    source: EngineSource,
    path: &Path,
    cwd: &Path,
    pin: ContentAuditPin,
    cancel: &CancelToken,
) -> Result<ContentAuditIdentity, AuditError> {
    let mut cmd = boris_command(path, cwd);
    cmd.arg("--version");
    let out = run_captured(cmd, None, cancel)?;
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
    let build_info_raw = run_captured(build_info, None, cancel)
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

/// The audit mode exposed by the pinned tool. Generic mode is a separate
/// artifact family: it emits findings/baseline JSON rather than poetry
/// reports, and this adapter never mixes the two flag surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditMode {
    Poetry,
    Generic,
}

impl AuditMode {
    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Poetry => "poetry",
            Self::Generic => "generic",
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
    /// Explicit absolute output directory selected by the caller. Callers
    /// orchestrating evidence storage should choose a fresh unique directory
    /// for each attempt: the adapter can compare pre/post filesystem state,
    /// but a fresh path is operational hygiene rather than causal proof.
    pub out: PathBuf,
    pub policy: Option<PathBuf>,
    pub previous_report: Option<PathBuf>,
    /// Generic mode only: workspace-confined JSON rule pack bytes. Capture
    /// Vector validates transport and confinement, never rule semantics.
    pub rule_pack: Option<PathBuf>,
    /// Generic mode only: an earlier findings.v1.json input for the pinned
    /// tool's factual baseline comparison.
    pub previous_findings: Option<PathBuf>,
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
    pub rule_pack: Option<PathBuf>,
    pub previous_findings: Option<PathBuf>,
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
    /// Artifact paths required by the pinned output contract at this format,
    /// in deterministic order. The ownership marker is required for every
    /// format; JSON, Markdown, and HTML add their own files.
    pub fn expected_artifacts(&self) -> Vec<PathBuf> {
        expected_artifacts(
            &self.out,
            self.mode,
            self.format,
            self.previous_findings.is_some(),
        )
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
        let rule_pack = self
            .rule_pack
            .as_deref()
            .map(|p| validate_input_spelling("--rules", p, InputKind::File))
            .transpose()?;
        let previous_findings = self
            .previous_findings
            .as_deref()
            .map(|p| validate_input_spelling("--previous-findings", p, InputKind::File))
            .transpose()?;
        validate_mode_inputs(
            self.mode,
            self.policy.is_some(),
            previous_report.is_some(),
            rule_pack.is_some(),
            &self.collections,
            self.page_family,
        )?;
        if let Some(rule_pack) = &rule_pack
            && !rule_pack.starts_with(&root)
        {
            return Err(AuditError::InputInvalid {
                flag: "--rules",
                path: rule_pack.clone(),
                reason: "must be confined below the audit workspace root",
            });
        }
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
        match self.mode {
            AuditMode::Poetry => {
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
            }
            AuditMode::Generic => {
                argv.push(flag_value("--out", out.as_os_str()));
                if let Some(rule_pack) = &rule_pack {
                    argv.push(flag_value("--rules", rule_pack.as_os_str()));
                }
                if let Some(previous_findings) = &previous_findings {
                    argv.push(flag_value(
                        "--previous-findings",
                        previous_findings.as_os_str(),
                    ));
                }
                if self.quiet {
                    argv.push(OsString::from("--quiet"));
                }
            }
        }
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
            rule_pack,
            previous_findings,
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

/// The audit's process-exit classes at the pin. Poetry exits `0` or `1`
/// according to the selected `--fail-on` class. Generic mode has no
/// `--fail-on`; there only exit `0` is completion. Unknown codes, signals,
/// and crash statuses are system failures, never audit verdicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditExit {
    Completed,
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
    pub fn from_outcome(outcome: ExitOutcome, mode: AuditMode) -> Option<Self> {
        match outcome {
            ExitOutcome::Exited { code: 0 } => Some(if mode == AuditMode::Generic {
                Self::Completed
            } else {
                Self::CompletedNoSelectedFindings
            }),
            // `--fail-on` is poetry-only. In generic mode upstream success is
            // exit 0 even when findings exist, so exit 1 is an unexpected
            // process ending rather than completion evidence.
            ExitOutcome::Exited { code: 1 } if mode == AuditMode::Poetry => {
                Some(Self::CompletedWithSelectedFindings)
            }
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
            Self::Completed
                | Self::CompletedNoSelectedFindings
                | Self::CompletedWithSelectedFindings
        )
    }
}

/// The observed before/after transition of the output path itself. These
/// states are filesystem observations only; they describe identity evidence,
/// not which process caused a transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputPathTransition {
    /// No node was observed at the output path before the child ran, and a
    /// directory was observed there after it exited.
    AbsentToDirectory,
    /// A directory was observed before and after, with a different
    /// filesystem identity.
    DirectoryIdentityChanged,
    /// A directory was observed before and after with the same filesystem
    /// identity.
    DirectoryIdentityUnchanged,
    /// Any other before/after combination, including disappearance or a
    /// non-directory node.
    Other,
    /// Identity evidence needed for the comparison was unavailable.
    IdentityUnknown,
}

impl OutputPathTransition {
    /// Whether this observation has the shape of the pinned upstream's
    /// stage-and-rename publication. This is a consistency check only.
    pub fn consistent_with_pinned_publication(self) -> bool {
        matches!(
            self,
            Self::AbsentToDirectory | Self::DirectoryIdentityChanged
        )
    }
}

/// Bounded artifact evidence after the process exits.
///
/// `ConsistentWithPinnedPublication` is possible only after exit 0 or 1 and
/// means exactly this: every artifact selected by the format is a non-empty
/// regular file, the ownership marker carries exact bytes, the output-path
/// transition is consistent with the pinned upstream's stage-and-rename
/// publication shape, no required file is the same filesystem object already
/// observed at the same artifact path before spawn, and every needed identity
/// comparison succeeded. Operationally, the positive result rules out one
/// narrow stale explanation: reuse of the same filesystem objects at the
/// same artifact paths. It does not rule out copied bytes or trees assembled
/// elsewhere.
///
/// This is **not causation or provenance proof**. The consistency inference
/// assumes the gated executable behaves as the pinned upstream; the exact
/// `--version` gate is anti-accident, not a security boundary. The pinned
/// upstream emits fixed marker bytes rather than a run-bound nonce, and this
/// adapter does not decode report JSON. A noncompliant child can copy stale
/// bytes or rename a hidden pre-assembled tree into an absent output path,
/// and either can be indistinguishable from a compliant publication. External
/// concurrent mutation is outside the evidence boundary as well. Stronger
/// provenance requires an upstream run-bound protocol or a trusted isolation
/// primitive; this type deliberately does not supply either.
///
/// `NotCompletionEvidence` is used for usage, I/O/ownership, contract-input,
/// unknown, signal, and crash endings. In `InconsistentWithPinnedPublication`,
/// `same_object_at_path` names required files whose post-run filesystem
/// identity is identical to the pre-spawn identity at the same path, while
/// `identity_unknown` names files whose identity comparison could not be
/// completed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditArtifactEvidence {
    ConsistentWithPinnedPublication {
        paths: Vec<PathBuf>,
        output_transition: OutputPathTransition,
    },
    InconsistentWithPinnedPublication {
        expected: Vec<PathBuf>,
        present: Vec<PathBuf>,
        missing: Vec<PathBuf>,
        invalid: Vec<PathBuf>,
        same_object_at_path: Vec<PathBuf>,
        identity_unknown: Vec<PathBuf>,
        output_transition: OutputPathTransition,
    },
    NotCompletionEvidence,
}

/// A finished process. `stderr_bytes` is raw diagnostic evidence up to the
/// engine capture bound; the adapter never branches on stderr prose.
#[derive(Debug, Clone)]
pub struct AuditOutput {
    pub run: PreparedAuditRun,
    pub outcome: ExitOutcome,
    pub process_exit: AuditExit,
    pub artifacts: AuditArtifactEvidence,
    pub stdout: String,
    pub stderr: String,
    pub stderr_bytes: Vec<u8>,
    pub duration_ms: u64,
}

impl AuditOutput {
    /// Artifact paths when the post-run tree is consistent with the pinned
    /// publication shape. These paths are not causal proof that this process
    /// produced their bytes; see [`AuditArtifactEvidence`] for the boundary.
    /// Any inconsistent state — including exit 0/1 with missing, invalid,
    /// same-object-at-path, or identity-unknown artifacts — returns `None`.
    pub fn publication_consistent_paths(&self) -> Option<&[PathBuf]> {
        if !self.process_exit.completed() {
            return None;
        }
        match &self.artifacts {
            AuditArtifactEvidence::ConsistentWithPinnedPublication { paths, .. } => Some(paths),
            AuditArtifactEvidence::InconsistentWithPinnedPublication { .. }
            | AuditArtifactEvidence::NotCompletionEvidence => None,
        }
    }

    /// Unknown process endings and inconsistent post-completion artifact
    /// trees are system/evidence failures, not audit findings and not clean
    /// runs.
    pub fn system_or_evidence_failure(&self) -> bool {
        matches!(self.process_exit, AuditExit::SystemFailure)
            || matches!(
                self.artifacts,
                AuditArtifactEvidence::InconsistentWithPinnedPublication { .. }
            )
    }
}

/// Validate, spawn, and wait. Cancellation kills the audit process tree and
/// returns `Engine(Cancelled)` before any spawn for a pre-cancelled token.
/// The returned artifact evidence is the bounded consistency contract on
/// [`AuditArtifactEvidence`], not causal provenance; orchestration should
/// choose a fresh unique output directory for each attempt.
pub fn run(
    audit: &ContentAuditIdentity,
    run: &AuditRun,
    cancel: &CancelToken,
) -> Result<AuditOutput, AuditError> {
    let prepared = run.prepare()?;
    let expected = prepared.expected_artifacts();
    let before = PreRunPublicationSnapshot::capture(&prepared.out, &expected);
    let mut cmd = boris_command(&audit.path, &prepared.cwd);
    cmd.args(&prepared.argv);
    let started = Instant::now();
    let captured = run_captured(cmd, None, cancel)?;
    let process_exit =
        AuditExit::from_outcome(captured.outcome, prepared.mode).ok_or(EngineError::Cancelled)?;
    let artifacts = if process_exit.completed() {
        inspect_run_artifacts(&prepared.out, &expected, &before)
    } else {
        AuditArtifactEvidence::NotCompletionEvidence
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

#[cfg(test)]
mod tests;
