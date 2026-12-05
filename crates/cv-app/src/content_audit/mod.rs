//! Shell-owned orchestration for pinned `boris-content-audit` workspace runs.
//! The worker claims `.cv/content-audit` evidence, resolves workspace-owned
//! inputs, and blocks off the UI loop; validation, process spawn, process-tree
//! cancellation, and exit classification remain inside `cv-engine`.

use cv_core::engine::EngineSource;
use cv_core::events::shell::{ContentAuditRunSummary, ContentAuditTerminal};
use cv_engine::content_audit::{
    self as engine, AuditArtifactEvidence, AuditError, AuditExit, AuditFormat, AuditMode, AuditRun,
    ContentAuditIdentity, FailOn, PageFamily,
};
use cv_engine::error::EngineError;
use cv_model::command::{ContentAuditJob, ContentAuditPageFamily};
use cv_model::modules::audit::{
    ContentAuditCompleteRun, ContentAuditDeltaBasis, ContentAuditEvidence, ContentAuditStaleness,
    POLICY_PATH,
};
use cv_model::new_workspace::{Notices, ShellNotice};
use cv_model::status::StatusOperationScope;
use cv_model::workbench::Workbench;
use cv_store::content_audit::{
    self as store, ArtifactConsistency, ArtifactEvidence, ExitClassification, Finished,
    OutputTransition, PreviousReportLink, RecordedPolicy, RecordedSource, RecordedTool,
    ReportState, RunRecord,
};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Instant;

pub mod scene;

const MAX_POLICY_BYTES: u64 = 1024 * 1024;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn source_label(source: &EngineSource) -> &'static str {
    match source {
        EngineSource::EnvOverride => engine::ENV_OVERRIDE,
        EngineSource::Bundled => "bundled",
        EngineSource::Path => "PATH",
        EngineSource::SiblingCheckout => "sibling checkout",
    }
}

fn family(f: ContentAuditPageFamily) -> PageFamily {
    match f {
        ContentAuditPageFamily::Markdown => PageFamily::Markdown,
        ContentAuditPageFamily::Textile => PageFamily::Textile,
        ContentAuditPageFamily::Cooklang => PageFamily::Cooklang,
    }
}

fn family_name(f: ContentAuditPageFamily) -> &'static str {
    match f {
        ContentAuditPageFamily::Markdown => "markdown",
        ContentAuditPageFamily::Textile => "textile",
        ContentAuditPageFamily::Cooklang => "cooklang",
    }
}

fn terminal(exit: AuditExit) -> ContentAuditTerminal {
    match exit {
        AuditExit::CompletedNoSelectedFindings => ContentAuditTerminal::CompletedNoSelectedFindings,
        AuditExit::CompletedWithSelectedFindings => {
            ContentAuditTerminal::CompletedWithSelectedFindings
        }
        AuditExit::UsageError => ContentAuditTerminal::UsageError,
        AuditExit::IoOrOwnershipError => ContentAuditTerminal::IoOrOwnershipError,
        AuditExit::ContractInputError => ContentAuditTerminal::ContractInputError,
        AuditExit::SystemFailure => ContentAuditTerminal::SystemFailure,
    }
}

fn exit_class(exit: AuditExit) -> ExitClassification {
    match exit {
        AuditExit::CompletedNoSelectedFindings => ExitClassification::CompletedNoSelectedFindings,
        AuditExit::CompletedWithSelectedFindings => {
            ExitClassification::CompletedWithSelectedFindings
        }
        AuditExit::UsageError => ExitClassification::UsageError,
        AuditExit::IoOrOwnershipError => ExitClassification::IoOrOwnershipError,
        AuditExit::ContractInputError => ExitClassification::ContractInputError,
        AuditExit::SystemFailure => ExitClassification::SystemFailure,
    }
}

fn summary(
    run_id: impl Into<String>,
    terminal: ContentAuditTerminal,
    detail: impl Into<String>,
) -> ContentAuditRunSummary {
    ContentAuditRunSummary {
        run_id: run_id.into(),
        terminal,
        detail: detail.into(),
        command: Vec::new(),
        exit_code: None,
        duration_ms: None,
        stderr_bytes: None,
        stderr_sha256: None,
        stderr_path: None,
        report_path: None,
        evidence_path: None,
    }
}

fn first_stderr_line(stderr: &str) -> String {
    const MAX: usize = 180;
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if line.chars().count() <= MAX {
        line.to_string()
    } else {
        format!("{}…", line.chars().take(MAX).collect::<String>())
    }
}

fn claim_content_audit_run(
    root: &Path,
    preferred: &str,
) -> Result<(store::RunLock, String), store::Error> {
    let root = &std::fs::canonicalize(root)?;
    let numbered = preferred
        .strip_prefix("content-audit-")
        .and_then(|n| n.parse::<u32>().ok());
    for attempt in 0..10_000u32 {
        let candidate = if attempt == 0 {
            preferred.to_string()
        } else if let Some(n) = numbered {
            format!("content-audit-{}", n + attempt)
        } else {
            format!("{preferred}-{}", attempt + 1)
        };
        match store::claim_run(root, &candidate) {
            Ok(lock) => return Ok((lock, candidate)),
            Err(store::Error::RunExists(_)) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(store::Error::RunExists(
        root.join(store::DIR).join(preferred),
    ))
}

fn resolve_policy(root: &Path) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    let path = cv_store::paths::confined(root, Path::new(POLICY_PATH))
        .map_err(|e| format!("workspace-confined resolution refused {POLICY_PATH}: {e}"))?;
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot inspect {POLICY_PATH}: {e}")),
    };
    if cv_store::paths::is_link(&meta) {
        return Err(format!("{POLICY_PATH} is a symlink or reparse point"));
    }
    if !meta.is_file() {
        return Err(format!("{POLICY_PATH} is not a regular file"));
    }
    if meta.len() > MAX_POLICY_BYTES {
        return Err(format!(
            "{POLICY_PATH} is {} bytes, above Capture Vector's {MAX_POLICY_BYTES}-byte policy bound",
            meta.len()
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {POLICY_PATH}: {e}"))?;
    Ok(Some((path, bytes)))
}

fn previous_report(root: &Path, record: &RunRecord) -> Option<(PathBuf, PreviousReportLink)> {
    if !matches!(record.report_format.as_str(), "json" | "all") {
        return None;
    }
    let series = store::series_key(record);
    let mut candidates: Vec<_> = store::inspect(root)
        .ok()?
        .into_iter()
        .filter_map(|item| {
            let rec = item.run.record.ok()?;
            (item.report.state == ReportState::Intact
                && store::series_key(&rec) == series
                && rec.finished.as_ref().is_some_and(|f| {
                    matches!(
                        f.exit,
                        ExitClassification::CompletedNoSelectedFindings
                            | ExitClassification::CompletedWithSelectedFindings
                    )
                }))
            .then_some(rec)
        })
        .collect();
    candidates
        .sort_by(|a, b| (a.started_ms, a.run_id.as_str()).cmp(&(b.started_ms, b.run_id.as_str())));
    let previous = candidates.pop()?;
    let path = root
        .join(store::DIR)
        .join(&previous.run_id)
        .join(store::OUT)
        .join("report.json");
    let bytes = std::fs::read(&path).ok()?;
    let spelling = path.display().to_string();
    Some((
        path,
        PreviousReportLink {
            run_id: Some(previous.run_id),
            path_sha256: store::path_sha256(&spelling),
            path: spelling,
            report_sha256: store::sha256_hex(&bytes),
            report_bytes: bytes.len() as u64,
        },
    ))
}

fn workspace_page_family(root: &Path) -> Result<ContentAuditPageFamily, String> {
    let path = root.join("boris.json");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ContentAuditPageFamily::Markdown);
        }
        Err(e) => return Err(format!("boris.json is not readable: {e}")),
    };
    let profile = cv_contracts::profile::decode_publication_profile(&bytes)
        .map_err(|e| format!("boris.json could not be decoded as a publication profile: {e}"))?;
    match profile
        .input_format
        .unwrap_or(cv_contracts::profile::InputFormat::Markdown)
    {
        cv_contracts::profile::InputFormat::Markdown => Ok(ContentAuditPageFamily::Markdown),
        cv_contracts::profile::InputFormat::Textile => Ok(ContentAuditPageFamily::Textile),
        cv_contracts::profile::InputFormat::Cook => Ok(ContentAuditPageFamily::Cooklang),
        cv_contracts::profile::InputFormat::Unknown => Err(
            "boris.json names an input_format this Capture Vector pin cannot audit truthfully"
                .into(),
        ),
    }
}

fn portable_artifacts(out: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|path| path.strip_prefix(out).ok())
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .collect()
}

fn artifact_evidence(evidence: &engine::AuditArtifactEvidence, out: &Path) -> ArtifactEvidence {
    match evidence {
        AuditArtifactEvidence::ConsistentWithPinnedPublication {
            paths,
            output_transition,
        } => ArtifactEvidence {
            consistency: ArtifactConsistency::ConsistentWithPinnedPublication,
            output_transition: Some(match output_transition {
                engine::OutputPathTransition::AbsentToDirectory => {
                    OutputTransition::AbsentToDirectory
                }
                engine::OutputPathTransition::DirectoryIdentityChanged => {
                    OutputTransition::DirectoryIdentityChanged
                }
                engine::OutputPathTransition::DirectoryIdentityUnchanged => {
                    OutputTransition::DirectoryIdentityUnchanged
                }
                engine::OutputPathTransition::Other => OutputTransition::Other,
                engine::OutputPathTransition::IdentityUnknown => OutputTransition::IdentityUnknown,
            }),
            expected: portable_artifacts(out, paths),
            present: portable_artifacts(out, paths),
            missing: Vec::new(),
            invalid: Vec::new(),
            same_object_at_path: Vec::new(),
            identity_unknown: Vec::new(),
        },
        AuditArtifactEvidence::InconsistentWithPinnedPublication {
            expected,
            present,
            missing,
            invalid,
            same_object_at_path,
            identity_unknown,
            output_transition,
        } => ArtifactEvidence {
            consistency: ArtifactConsistency::InconsistentWithPinnedPublication,
            output_transition: Some(match output_transition {
                engine::OutputPathTransition::AbsentToDirectory => {
                    OutputTransition::AbsentToDirectory
                }
                engine::OutputPathTransition::DirectoryIdentityChanged => {
                    OutputTransition::DirectoryIdentityChanged
                }
                engine::OutputPathTransition::DirectoryIdentityUnchanged => {
                    OutputTransition::DirectoryIdentityUnchanged
                }
                engine::OutputPathTransition::Other => OutputTransition::Other,
                engine::OutputPathTransition::IdentityUnknown => OutputTransition::IdentityUnknown,
            }),
            expected: portable_artifacts(out, expected),
            present: portable_artifacts(out, present),
            missing: portable_artifacts(out, missing),
            invalid: portable_artifacts(out, invalid),
            same_object_at_path: portable_artifacts(out, same_object_at_path),
            identity_unknown: portable_artifacts(out, identity_unknown),
        },
        AuditArtifactEvidence::NotCompletionEvidence => ArtifactEvidence::not_completion(),
    }
}

fn evidence_relpath(run_id: &str, tail: &str) -> String {
    format!("{}/{run_id}/{tail}", store::DIR)
}

fn decode_report(
    rec: &RunRecord,
    out: &Path,
    content_input_identity: Option<String>,
) -> Option<ContentAuditEvidence> {
    let finished = rec.finished.as_ref()?;
    if !matches!(
        finished.exit,
        ExitClassification::CompletedNoSelectedFindings
            | ExitClassification::CompletedWithSelectedFindings
    ) || finished.artifacts.consistency != ArtifactConsistency::ConsistentWithPinnedPublication
        || !matches!(rec.report_format.as_str(), "json" | "all")
    {
        return None;
    }
    let path = out.join("report.v2.json");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            return Some(ContentAuditEvidence::failed(
                &rec.run_id,
                format!("report.v2.json could not be read for typed handoff: {e}"),
            ));
        }
    };
    match cv_contracts::content_audit::ReportV2::decode(&bytes) {
        Ok(report) => {
            let mut run = ContentAuditCompleteRun::new(&rec.run_id, report);
            run.evidence_path = Some(evidence_relpath(&rec.run_id, "out/report.v2.json"));
            run.content_input_identity = content_input_identity;
            run.staleness = ContentAuditStaleness::Current;
            run.delta_basis = ContentAuditDeltaBasis {
                previous_run_id: rec
                    .previous_report
                    .as_ref()
                    .and_then(|link| link.run_id.clone()),
                previous_report_path: rec.previous_report.as_ref().map(|link| link.path.clone()),
            };
            Some(ContentAuditEvidence::complete(run))
        }
        Err(e) => Some(ContentAuditEvidence::failed(
            &rec.run_id,
            format!("report.v2.json failed typed schema-v2 decode: {e}"),
        )),
    }
}

struct WorkerOutcome {
    actual_run_id: Option<String>,
    summary: ContentAuditRunSummary,
    evidence: Option<ContentAuditEvidence>,
}

fn write_refusal(
    lock: &store::RunLock,
    mut rec: RunRecord,
    reason: String,
) -> Result<(RunRecord, ContentAuditRunSummary), String> {
    rec.refuse(reason.clone());
    store::write(lock, &rec).map_err(|e| e.to_string())?;
    let mut out = summary(&rec.run_id, ContentAuditTerminal::Refused, &reason);
    out.command = rec.argv.clone();
    out.evidence_path = Some(evidence_relpath(&rec.run_id, ""));
    Ok((rec, out))
}

fn workspace_identity_evidence_matches(
    root: &Path,
    expected: &cv_engine::adopt::ExpectedWorkspaceInstance,
) -> bool {
    let current_file = cv_engine::file_identity::identity(root);
    let Ok(current_token) = cv_store::workspace_instance::read(root) else {
        return false;
    };
    let Ok(current_lock) = cv_store::workspace_mutation::current_identity(root) else {
        return false;
    };
    current_token.as_deref() == Some(expected.token.as_str())
        && current_file == expected.file
        && expected.mutation_lock == current_lock
}

fn workspace_instance_matches(
    root: &Path,
    expected: &cv_engine::adopt::ExpectedWorkspaceInstance,
    held_lock: &cv_store::workspace_mutation::WorkspaceMutationLock,
) -> bool {
    let Ok(held_lock) = held_lock.identity() else {
        return false;
    };
    workspace_identity_evidence_matches(root, expected)
        && matches!(
            (expected.mutation_lock, held_lock),
            (Some(expected), Some(held)) if expected == held
        )
}

fn identity_changed_outcome(actual: &str) -> WorkerOutcome {
    WorkerOutcome {
        actual_run_id: Some(actual.into()),
        summary: summary(
            actual,
            ContentAuditTerminal::WorkerFailed,
            "the workspace identity changed during the audit; completion evidence was not written or merged",
        ),
        evidence: None,
    }
}

fn discover_audit(
    job: &ContentAuditJob,
    root: &Path,
    requested: &str,
    audit_override: Option<ContentAuditIdentity>,
) -> Result<ContentAuditIdentity, Box<WorkerOutcome>> {
    let discovery_instance = match cv_store::workspace_instance::ensure(root) {
        Ok(instance) => instance,
        Err(e) => {
            return Err(Box::new(WorkerOutcome {
                actual_run_id: None,
                summary: summary(
                    requested,
                    ContentAuditTerminal::WorkerFailed,
                    format!("workspace instance evidence is unusable: {e}"),
                ),
                evidence: None,
            }));
        }
    };
    let discovery_expected = cv_engine::adopt::ExpectedWorkspaceInstance::new(
        discovery_instance,
        cv_engine::file_identity::identity(root),
        cv_store::workspace_mutation::current_identity(root)
            .ok()
            .flatten(),
    );
    let audit = match audit_override {
        Some(audit) => audit,
        None => {
            let locator = engine::locator_from_env(root);
            match engine::locate_with_cancel(&locator, root, engine::PINNED, &job.cancel) {
                Ok(audit) => audit,
                Err(e) => {
                    let terminal = if job.cancel.is_cancelled() {
                        ContentAuditTerminal::Cancelled
                    } else {
                        ContentAuditTerminal::WorkerFailed
                    };
                    return Err(Box::new(WorkerOutcome {
                        actual_run_id: None,
                        summary: summary(requested, terminal, e.to_string()),
                        evidence: None,
                    }));
                }
            }
        }
    };
    if workspace_identity_evidence_matches(root, &discovery_expected) {
        Ok(audit)
    } else {
        Err(Box::new(WorkerOutcome {
            actual_run_id: None,
            summary: summary(
                requested,
                ContentAuditTerminal::WorkerFailed,
                "the workspace identity changed during content-audit binary discovery; the stale run was not started",
            ),
            evidence: None,
        }))
    }
}

fn execute(
    job: &ContentAuditJob,
    audit_override: Option<ContentAuditIdentity>,
    notices: &Notices,
    actual_run_id: &mut Option<String>,
) -> WorkerOutcome {
    let requested = job.run_id.clone();
    let root = match std::fs::canonicalize(&job.workspace) {
        Ok(root) => root,
        Err(e) => {
            return WorkerOutcome {
                actual_run_id: None,
                summary: summary(
                    &requested,
                    ContentAuditTerminal::WorkerFailed,
                    format!("workspace {} is not readable: {e}", job.workspace.display()),
                ),
                evidence: None,
            };
        }
    };
    let audit = match discover_audit(job, &root, &requested, audit_override) {
        Ok(audit) => audit,
        Err(outcome) => return *outcome,
    };
    let (lock, actual) = match claim_content_audit_run(&root, &requested) {
        Ok(claimed) => claimed,
        Err(e) => {
            return WorkerOutcome {
                actual_run_id: None,
                summary: summary(
                    &requested,
                    ContentAuditTerminal::WorkerFailed,
                    format!("content-audit evidence could not be claimed: {e}"),
                ),
                evidence: None,
            };
        }
    };
    *actual_run_id = Some(actual.clone());
    let mut actual_job = job.clone();
    actual_job.run_id = actual.clone();
    notices.send(ShellNotice::ContentAuditStarted {
        requested,
        job: actual_job,
    });

    let finish_refusal = |rec: RunRecord, reason: String| -> WorkerOutcome {
        match write_refusal(&lock, rec, reason) {
            Ok((_, summary)) => WorkerOutcome {
                actual_run_id: Some(actual.clone()),
                summary,
                evidence: None,
            },
            Err(e) => WorkerOutcome {
                actual_run_id: Some(actual.clone()),
                summary: summary(
                    &actual,
                    ContentAuditTerminal::WorkerFailed,
                    format!("the refusal could not be recorded: {e}"),
                ),
                evidence: None,
            },
        }
    };

    let mut seed_rec = RunRecord::started(
        &actual,
        AuditMode::Poetry.cli_name(),
        job.page_family.map(family_name).unwrap_or("unknown"),
        RecordedTool {
            tool_id: audit.tool_id.clone(),
            source: source_label(&audit.source).into(),
            path: audit.path.display().to_string(),
            build_info_raw: audit.build_info_raw.clone(),
        },
        RecordedSource {
            root_sha256: store::path_sha256(&root.display().to_string()),
            root: root.display().to_string(),
            content_root: String::new(),
            revision: None,
        },
        now_ms(),
    );
    seed_rec.collections = job.collections.clone();
    seed_rec.report_format = "json".into();
    seed_rec.fail_on = "structural".into();
    seed_rec.quiet = job.quiet;

    if cfg!(windows) {
        return finish_refusal(
            seed_rec,
            "boris-content-audit is unsupported on Windows at the ratified pin; macOS and Linux are the supported platforms".into(),
        );
    }

    let workspace_instance = match cv_store::workspace_instance::ensure(&root) {
        Ok(instance) => instance,
        Err(e) => {
            return finish_refusal(
                seed_rec,
                format!("workspace instance evidence is unusable; the run was not started: {e}"),
            );
        }
    };
    let _workspace_mutation = match cv_store::workspace_mutation::lock(&root) {
        Ok(lock) => lock,
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
            return finish_refusal(
                seed_rec,
                "workspace is busy with another mutation, migration adoption, or content audit; try again when it completes".into(),
            );
        }
        Err(e) => {
            return finish_refusal(
                seed_rec,
                format!("workspace mutation evidence could not be locked: {e}"),
            );
        }
    };

    let expected_instance = cv_engine::adopt::ExpectedWorkspaceInstance::new(
        workspace_instance.clone(),
        cv_engine::file_identity::identity(&root),
        _workspace_mutation.identity().ok().flatten(),
    );

    let input = crate::snapshot::content_input(&root);
    let input_path = PathBuf::from(&input);
    let page_family = match job.page_family {
        Some(family) => family,
        None => match workspace_page_family(&root) {
            Ok(family) => family,
            Err(reason) => {
                let mut rec = seed_rec;
                rec.source.content_root = input.clone();
                return finish_refusal(rec, reason);
            }
        },
    };
    let root_input = input_path
        .components()
        .all(|c| c == std::path::Component::CurDir);
    let content_identity = Some(format!(
        "cv-instance:{workspace_instance}:input:{}",
        store::path_sha256(&input)
    ));
    let mut rec = seed_rec;
    rec.page_family = family_name(page_family).into();
    rec.source.content_root = input.clone();

    if root_input {
        return finish_refusal(
            rec,
            "root-input workspaces are unsupported: the content audit requires a named content root below the project root".into(),
        );
    }
    let policy = match resolve_policy(&root) {
        Ok(Some(policy)) => Some(policy),
        Ok(None) => {
            return finish_refusal(
                rec,
                format!(
                    "{POLICY_PATH} is absent; Capture Vector will not run a zero-population audit"
                ),
            );
        }
        Err(reason) => return finish_refusal(rec, reason),
    };
    let policy_path = policy.as_ref().map(|(path, _)| path.clone());
    if let Some((path, bytes)) = policy {
        rec.policy = Some(RecordedPolicy {
            path_sha256: store::path_sha256(&path.display().to_string()),
            path: path.display().to_string(),
            digest: store::sha256_hex(&bytes),
            bytes: bytes.len() as u64,
        });
    }
    let previous = previous_report(&root, &rec);
    let previous_path = previous.as_ref().map(|(path, _)| path.clone());
    if let Some((_, link)) = previous {
        rec.previous_report = Some(link);
    }
    let run = AuditRun {
        mode: AuditMode::Poetry,
        root: root.clone(),
        content_root: input_path,
        out: lock.out(),
        policy: policy_path,
        previous_report: previous_path,
        collections: job.collections.clone(),
        format: AuditFormat::Json,
        fail_on: FailOn::Structural,
        quiet: job.quiet,
        revision: None,
        page_family: family(page_family),
    };
    let prepared = match run.prepare() {
        Ok(prepared) => prepared,
        Err(e) => return finish_refusal(rec, e.to_string()),
    };
    rec.argv = prepared
        .argv
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if !workspace_instance_matches(&root, &expected_instance, &_workspace_mutation) {
        return identity_changed_outcome(&actual);
    }
    if let Err(e) = store::write(&lock, &rec) {
        return WorkerOutcome {
            actual_run_id: Some(actual.clone()),
            summary: summary(
                &actual,
                ContentAuditTerminal::WorkerFailed,
                format!("the run record could not be written before spawn: {e}"),
            ),
            evidence: None,
        };
    }

    let command = std::iter::once(audit.path.display().to_string())
        .chain(rec.argv.iter().cloned())
        .collect::<Vec<_>>();
    let wait_started = Instant::now();
    let output = match engine::run(&audit, &run, &job.cancel) {
        Ok(output) => output,
        Err(AuditError::Engine(e)) => {
            if !workspace_instance_matches(&root, &expected_instance, &_workspace_mutation) {
                return identity_changed_outcome(&actual);
            }
            let cancelled = matches!(e, EngineError::Cancelled) && job.cancel.is_cancelled();
            let classification = if cancelled {
                ExitClassification::Cancelled
            } else {
                ExitClassification::SystemFailure
            };
            rec.finish(Finished {
                exit_code: None,
                exit: classification,
                outcome: e.to_string(),
                duration_ms: wait_started.elapsed().as_millis() as u64,
                artifacts: ArtifactEvidence::not_completion(),
                artifact_hashes: Vec::new(),
            });
            let write_error = store::write(&lock, &rec).err().map(|e| e.to_string());
            let term = if cancelled {
                ContentAuditTerminal::Cancelled
            } else {
                ContentAuditTerminal::WorkerFailed
            };
            let mut out = summary(&actual, term, write_error.unwrap_or_else(|| e.to_string()));
            out.command = command;
            out.duration_ms = rec.finished.as_ref().map(|f| f.duration_ms);
            out.evidence_path = Some(evidence_relpath(&actual, ""));
            return WorkerOutcome {
                actual_run_id: Some(actual.clone()),
                summary: out,
                evidence: None,
            };
        }
        Err(e) => return finish_refusal(rec, e.to_string()),
    };

    if !workspace_instance_matches(&root, &expected_instance, &_workspace_mutation) {
        return identity_changed_outcome(&actual);
    }
    let (len, sha256) = match store::write_stderr(&lock, &output.stderr_bytes) {
        Ok(done) => done,
        Err(e) => {
            return WorkerOutcome {
                actual_run_id: Some(actual.clone()),
                summary: summary(
                    &actual,
                    ContentAuditTerminal::WorkerFailed,
                    format!("stderr evidence could not be recorded: {e}"),
                ),
                evidence: None,
            };
        }
    };
    rec.stderr_bytes = Some(len);
    rec.stderr_sha256 = Some(sha256.clone());
    let artifacts = artifact_evidence(&output.artifacts, &output.run.out);
    let artifact_paths: Vec<PathBuf> = match &output.artifacts {
        AuditArtifactEvidence::ConsistentWithPinnedPublication { paths, .. } => paths.clone(),
        AuditArtifactEvidence::InconsistentWithPinnedPublication { present, .. } => present.clone(),
        AuditArtifactEvidence::NotCompletionEvidence => Vec::new(),
    };
    let artifact_hashes = match store::hash_tool_artifacts(&lock, &artifact_paths) {
        Ok(hashes) => hashes,
        Err(e) => {
            return WorkerOutcome {
                actual_run_id: Some(actual.clone()),
                summary: summary(
                    &actual,
                    ContentAuditTerminal::WorkerFailed,
                    format!("report artifact evidence could not be hashed: {e}"),
                ),
                evidence: None,
            };
        }
    };
    if !workspace_instance_matches(&root, &expected_instance, &_workspace_mutation) {
        return identity_changed_outcome(&actual);
    }
    let exit_code = match output.outcome {
        cv_engine::exit::ExitOutcome::Exited { code } => Some(code),
        cv_engine::exit::ExitOutcome::Signaled { .. } | cv_engine::exit::ExitOutcome::Killed => {
            None
        }
    };
    let outcome = match output.outcome {
        cv_engine::exit::ExitOutcome::Exited { code } => format!("exited {code}"),
        cv_engine::exit::ExitOutcome::Signaled { signal } => format!("signal {signal}"),
        cv_engine::exit::ExitOutcome::Killed => "killed".into(),
    };
    rec.finish(Finished {
        exit_code,
        exit: exit_class(output.process_exit),
        outcome: outcome.clone(),
        duration_ms: output.duration_ms,
        artifacts,
        artifact_hashes,
    });
    if let Err(e) = store::write(&lock, &rec) {
        return WorkerOutcome {
            actual_run_id: Some(actual.clone()),
            summary: summary(
                &actual,
                ContentAuditTerminal::WorkerFailed,
                format!("the finished run record could not be written: {e}"),
            ),
            evidence: None,
        };
    }

    if !workspace_instance_matches(&root, &expected_instance, &_workspace_mutation) {
        return identity_changed_outcome(&actual);
    }
    let report_path = (output.process_exit.completed()
        && matches!(
            rec.finished.as_ref().map(|f| &f.artifacts.consistency),
            Some(ArtifactConsistency::ConsistentWithPinnedPublication)
        )
        && matches!(rec.report_format.as_str(), "json" | "all"))
    .then(|| evidence_relpath(&actual, "out/report.v2.json"));
    let evidence = decode_report(&rec, &output.run.out, content_identity);
    let mut terminal_state = terminal(output.process_exit);
    if output.process_exit.completed() {
        if matches!(
            rec.finished.as_ref().map(|f| &f.artifacts.consistency),
            Some(ArtifactConsistency::InconsistentWithPinnedPublication)
        ) {
            terminal_state = ContentAuditTerminal::ArtifactInconsistent;
        } else if matches!(evidence, Some(ContentAuditEvidence::Failed(_))) {
            terminal_state = ContentAuditTerminal::ReportDecodeFailure;
        }
    }
    let detail = if output.stderr.trim().is_empty() {
        outcome.clone()
    } else {
        first_stderr_line(&output.stderr)
    };
    let mut final_summary = summary(&actual, terminal_state, detail);
    final_summary.command = command;
    final_summary.exit_code = exit_code;
    final_summary.duration_ms = Some(output.duration_ms);
    final_summary.stderr_bytes = Some(len);
    final_summary.stderr_sha256 = Some(sha256);
    final_summary.stderr_path = Some(evidence_relpath(&actual, store::STDERR_LOG));
    final_summary.report_path = report_path;
    final_summary.evidence_path = Some(evidence_relpath(&actual, ""));
    WorkerOutcome {
        actual_run_id: Some(actual.clone()),
        summary: final_summary,
        evidence,
    }
}

/// Start `job` on a named shell-owned worker. The optional identity is a
/// test seam for a fake audit binary; production locates and gates inside the
/// worker so binary discovery never blocks the UI loop.
pub fn spawn_content_audit_with(
    wb: &mut Workbench,
    job: ContentAuditJob,
    audit_override: Option<ContentAuditIdentity>,
) -> Option<JoinHandle<()>> {
    wb.register_status_operation(job.operation, StatusOperationScope::Workspace);
    let notices = wb.notices();
    let notice_job = job.clone();
    let worker_job = job.clone();
    let worker = std::thread::Builder::new()
        .name(format!("content-audit-{}", job.run_id))
        .spawn(move || {
            let mut actual_run_id = None;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute(&worker_job, audit_override, &notices, &mut actual_run_id)
            }))
            .unwrap_or_else(|_| {
                let run_id = actual_run_id.clone().unwrap_or_else(|| worker_job.run_id.clone());
                WorkerOutcome {
                    actual_run_id,
                    summary: summary(
                        run_id,
                        ContentAuditTerminal::WorkerFailed,
                        "the content-audit worker panicked; the run evidence is interrupted rather than finished",
                    ),
                    evidence: None,
                }
            });
            notices.send(ShellNotice::ContentAuditFinished {
                job: notice_job.clone(),
                actual_run_id: outcome.actual_run_id,
                summary: outcome.summary,
            });
            if let Some(evidence) = outcome.evidence {
                notices.send(ShellNotice::ContentAuditEvidence {
                    workspace: notice_job.workspace.clone(),
                    evidence,
                });
            }
        });
    match worker {
        Ok(handle) => Some(handle),
        Err(e) => {
            let notices = wb.notices();
            notices.send(ShellNotice::ContentAuditFinished {
                job: job.clone(),
                actual_run_id: None,
                summary: summary(
                    &job.run_id,
                    ContentAuditTerminal::WorkerFailed,
                    format!("the content-audit worker could not start: {e}"),
                ),
            });
            None
        }
    }
}

pub fn spawn_content_audit(wb: &mut Workbench, job: ContentAuditJob) -> Option<JoinHandle<()>> {
    spawn_content_audit_with(wb, job, None)
}
