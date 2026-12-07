//! `shell.workspace.new`: a fresh workspace from one of the starter
//! archetypes the located Boris lists. The shell asks with a Form; the
//! composition root runs `boris init` through cv-engine on a worker, and
//! the result opens as the workspace or returns to the form as its error.
//! What a starter holds, and which folders may take one, is Boris's.

use crate::adoption::{ADOPT_NEW_DIALOG, AdoptionRequest, AdoptionTarget};
use crate::command::{ImportJob, Intent};
use crate::dialog::{ActionTone, DialogAnswer, DialogKind, DialogSpec, Field, Pick, Progress};
use crate::status::{StatusNotice, StatusOperation};
use crate::workbench::{ShellRequest, Waker, Workbench};
use cv_core::engine::{CancelToken, ExitClass};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

mod recovery;

pub const NEW: &str = "shell.workspace.new";
/// Deep link into New workspace for an opened empty folder: same form,
/// with that folder prefilled as the location for a child workspace.
pub const NEW_HERE: &str = "shell.workspace.new-here";
pub const CREATING: &str = "shell.workspace.creating";
/// Why New workspace waits before the engine has been asked.
pub const LOCATING: &str = "Boris has not been located yet";

/// The archetype names `boris init --help` lists, in its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archetypes {
    pub names: Vec<String>,
    /// Index of the one `--type` defaults to.
    pub default: usize,
}

/// What the form asked for: `parent/name`, written by `archetype`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorkspace {
    pub parent: PathBuf,
    pub name: String,
    pub archetype: String,
}

impl NewWorkspace {
    pub fn target(&self) -> PathBuf {
        self.parent.join(&self.name)
    }

    /// The form's own checks: one plain folder name under an absolute
    /// location. Whether that folder may take a starter is Boris's call.
    /// The field id rides with the error so the dialog can retire the
    /// verdict as soon as that field is edited.
    fn check(&self) -> Result<(), (&'static str, String)> {
        let n = self.name.as_str();
        if n.is_empty() {
            return Err(("name", "Name the new folder.".into()));
        }
        if n == "." || n == ".." || n.contains(['/', '\\']) || n.starts_with('-') {
            return Err((
                "name",
                "The folder name must be one plain name, not a path or a flag.".into(),
            ));
        }
        if !self.parent.is_absolute() {
            return Err(("parent", "Choose a location for the new folder.".into()));
        }
        Ok(())
    }
}

/// One creation request and the token that cancels it. The token is
/// shared verbatim with cv-engine, so dismissing progress kills the child
/// process tree rather than merely hiding the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceCreation {
    pub draft: NewWorkspace,
    pub cancel: CancelToken,
    /// Causal shell-status identity for the init/adoption operation.
    pub operation: StatusOperation,
}

impl WorkspaceCreation {
    pub fn new(draft: NewWorkspace) -> Self {
        Self {
            draft,
            cancel: CancelToken::new(),
            operation: StatusOperation::mint(),
        }
    }
}

/// Shell-level results from worker threads. Unlike `Inbound`, these
/// outlive a project switch: they are about which project comes next.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellNotice {
    /// What New workspace can offer; `Err` is why it is unavailable.
    Archetypes(Result<Archetypes, String>),
    Created {
        creation: WorkspaceCreation,
        result: Result<PathBuf, String>,
    },
    /// A migration-run adoption worker finished. Success with
    /// `new_workspace` opens the adopted workspace through the ordinary
    /// path; errors are disclosed in place.
    Adopted {
        run_id: String,
        /// Stable cancellation identity of the adoption operation this notice belongs to.
        cancel: CancelToken,
        /// Causal shell-status identity of that same operation.
        operation: StatusOperation,
        result: Result<crate::adoption::AdoptionReport, String>,
    },
    ImportStarted {
        /// The candidate id the wizard staged before the atomic filesystem
        /// claim resolved collisions.
        requested: String,
        /// The job whose id was actually claimed and is now running.
        job: ImportJob,
    },
    ImportFinished {
        /// The original request. `job.run_id` is the wizard's candidate id,
        /// not proof of the claimed run's identity.
        job: ImportJob,
        /// The collision-resolved run the worker actually claimed, once
        /// claiming succeeded. `None` means the attempt failed before any run
        /// identity existed (or the worker panicked before reporting it).
        actual_run_id: Option<String>,
        /// An error means the composition root could not even record the
        /// attempt; ordinary lab failures are recorded in the run itself.
        result: Result<(), String>,
    },
    /// Decoded link-audit evidence from one finished utility run. It is
    /// handed to Audit only; no lab row ever enters the publish ruleset.
    LinkAuditEvidence {
        workspace: PathBuf,
        run_id: String,
        findings: Vec<crate::modules::audit::LinkAuditEvidence>,
    },
    /// A content-audit worker atomically claimed its actual run id.
    ContentAuditStarted {
        /// The candidate id requested before collision resolution.
        requested: String,
        /// The job whose id was actually claimed and is now running.
        job: crate::command::ContentAuditJob,
    },
    /// A content-audit worker reached a terminal state. This notice is
    /// sent exactly once even for refusal, cancellation, panic, or a failed
    /// worker spawn; `summary` carries the Activity evidence then known.
    ContentAuditFinished {
        job: crate::command::ContentAuditJob,
        /// The collision-resolved run once claiming succeeded.
        actual_run_id: Option<String>,
        summary: cv_core::events::shell::ContentAuditRunSummary,
    },
    /// Decoded content-audit evidence from one finished run. Complete
    /// report-producing runs merge into Audit; failed runs are a no-op there.
    ContentAuditEvidence {
        workspace: PathBuf,
        evidence: crate::modules::audit::ContentAuditEvidence,
    },
}

/// `Send` handle for [`ShellNotice`]s: enqueue and wake the UI loop.
#[derive(Clone)]
pub struct Notices {
    pub(crate) tx: Sender<ShellNotice>,
    pub(crate) waker: Arc<Mutex<Option<Waker>>>,
}

impl Notices {
    pub fn send(&self, n: ShellNotice) {
        if self.tx.send(n).is_ok()
            && let Some(w) = self
                .waker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
        {
            w();
        }
    }
}

fn content_audit_terminal_text(summary: &cv_core::events::shell::ContentAuditRunSummary) -> String {
    use cv_core::events::shell::ContentAuditTerminal as T;
    let base = match summary.terminal {
        T::Completed => format!("content audit {} finished", summary.run_id),
        T::CompletedNoSelectedFindings => format!(
            "content audit {} finished with no selected findings",
            summary.run_id
        ),
        T::CompletedWithSelectedFindings => format!(
            "content audit {} finished with selected findings",
            summary.run_id
        ),
        T::UsageError => format!("content audit {} ended in a usage error", summary.run_id),
        T::IoOrOwnershipError => format!(
            "content audit {} ended in an I/O or ownership error",
            summary.run_id
        ),
        T::ContractInputError => format!(
            "content audit {} rejected its policy or previous-report input",
            summary.run_id
        ),
        T::SystemFailure => format!("content audit {} ended abnormally", summary.run_id),
        T::ArtifactInconsistent => format!(
            "content audit {} finished but its report artifacts are inconsistent",
            summary.run_id
        ),
        T::ReportDecodeFailure => format!(
            "content audit {} finished but its report failed typed decoding",
            summary.run_id
        ),
        T::Cancelled => format!("content audit {} was cancelled", summary.run_id),
        T::Refused => format!("content audit {} was refused before it ran", summary.run_id),
        T::WorkerFailed => format!("content audit {} could not be completed", summary.run_id),
    };
    if summary.detail.is_empty() {
        format!("{base} · see Activity")
    } else {
        format!("{base}: {} · see Activity", summary.detail)
    }
}

fn count_text(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn adoption_gate_suffix(report: &crate::adoption::AdoptionReport) -> String {
    let validation_failed = report.validate != ExitClass::Ok;
    let build_skipped = report.build.is_none();
    let build_failed = report.build.is_some_and(|build| build != ExitClass::Ok);
    match (validation_failed, build_failed, build_skipped) {
        (true, true, _) => " · validation and the build failed · see Activity".into(),
        (true, false, true) => {
            " · validation failed and the build did not run · see Activity".into()
        }
        (true, false, false) => " · validation failed · see Activity".into(),
        (false, true, _) => " · the build failed · see Activity".into(),
        (false, false, true) => " · the build did not run · see Activity".into(),
        (false, false, false) => String::new(),
    }
}

fn adoption_status(run_id: &str, report: &crate::adoption::AdoptionReport) -> String {
    let gate = adoption_gate_suffix(report);
    // An in-place asset-filename transformation records no adopted pages;
    // it moved assets and rewrote Markdown references in place.
    if !report.new_workspace && report.pages == 0 && report.markdown_writes + report.assets > 0 {
        // Collision-bound operations are disclosed, not silently absent
        // from the applied counts.
        let skipped = if report.skipped_collisions > 0 {
            format!(
                " · skipped {} on collisions",
                count_text(report.skipped_collisions, "operation", "operations")
            )
        } else {
            String::new()
        };
        return format!(
            "applied {} and {} from {run_id} in {}{}{}",
            count_text(report.assets, "asset rename", "asset renames"),
            count_text(
                report.markdown_writes,
                "Markdown rewrite",
                "Markdown rewrites"
            ),
            report.destination,
            skipped,
            gate
        );
    }
    format!(
        "adopted {} and {} from {run_id} into {}{}",
        count_text(report.pages, "page", "pages"),
        count_text(report.assets, "asset", "assets"),
        report.destination,
        gate
    )
}

impl Workbench {
    fn open_new_workspace(&mut self, draft: Option<NewWorkspace>) {
        if self.create_cancel.is_some() {
            self.outcome_status("A workspace is already being created.");
            return;
        }
        match self.archetypes.clone() {
            Ok(a) => {
                let spec = self.new_workspace_form(&a, draft.as_ref(), None);
                self.apply(Intent::dialog(spec));
            }
            Err(why) => {
                self.outcome_status(format!("New workspace is unavailable: {why}"));
            }
        }
    }

    /// `shell.workspace.new`: ask with the form, or say why it can't.
    pub(crate) fn new_workspace(&mut self) {
        self.open_new_workspace(None);
    }

    fn new_workspace_form(
        &self,
        a: &Archetypes,
        draft: Option<&NewWorkspace>,
        error: Option<String>,
    ) -> DialogSpec {
        let names: Vec<&str> = a.names.iter().map(String::as_str).collect();
        let selected = draft
            .and_then(|d| a.names.iter().position(|n| *n == d.archetype))
            .unwrap_or(a.default);
        let parent = draft
            .map(|d| d.parent.clone())
            .or_else(|| {
                self.session
                    .workspace
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
            })
            .or_else(|| self.new_parent.clone())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let name = draft.map(|d| d.name.as_str()).unwrap_or_default();
        let mut spec = DialogSpec::new(
            NEW,
            "New workspace",
            DialogKind::Form(vec![
                Field::choice("archetype", "Starter", &names, selected)
                    .hint("The starter boris init writes, from its own list."),
                Field::path("parent", "Location", &parent, Pick::Folder),
                Field::text("name", "Folder name", name)
                    .placeholder("my-site")
                    .hint("A new folder; Boris refuses one that is not empty."),
            ]),
        )
        .body("Boris writes a starter site into a new folder and checks that it builds.")
        .cancel("Cancel")
        .action("create", "Create", ActionTone::Primary);
        if let Some(e) = error {
            spec = spec.error(e);
        }
        spec
    }

    /// Open the ordinary New workspace form for an adoption. The answer
    /// stays shell-routed, but successful validation produces an adoption
    /// job rather than a bare starter workspace.
    pub(crate) fn adopt_new_workspace(&mut self, run_id: &str, suggested: Option<&str>) {
        if self.create_cancel.is_some() {
            self.outcome_status("A workspace is already being created.");
            return;
        }
        match self.archetypes.clone() {
            Ok(a) => {
                let archetype = suggested
                    .filter(|s| a.names.iter().any(|n| n == s))
                    .map(str::to_string)
                    .or_else(|| a.names.get(a.default).cloned())
                    .unwrap_or_default();
                let parent = self
                    .session
                    .workspace
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .or_else(|| self.new_parent.clone())
                    .unwrap_or_default();
                let draft = NewWorkspace {
                    parent,
                    name: run_id.to_string(),
                    archetype,
                };
                let mut spec = self.new_workspace_form(&a, Some(&draft), None);
                spec.id = ADOPT_NEW_DIALOG.into();
                spec.title = format!("Adopt {} into a new workspace", run_id);
                spec.context = Some(run_id.to_string());
                self.apply(Intent::dialog(spec));
            }
            Err(why) => {
                self.outcome_status(format!("New workspace is unavailable: {why}"));
            }
        }
    }

    /// Validate the adoption form exactly like New workspace, then hand a
    /// complete adoption request back to the shell.
    pub(crate) fn adopt_new_workspace_answer(&mut self, answer: &DialogAnswer) {
        if answer.action.is_none() {
            return;
        }
        let Some(run_id) = answer.context.clone() else {
            return;
        };
        let Ok(a) = self.archetypes.clone() else {
            return;
        };
        let text = |k: &str| answer.text(k).unwrap_or_default().trim().to_string();
        let draft = NewWorkspace {
            parent: PathBuf::from(text("parent")),
            name: text("name"),
            archetype: text("archetype"),
        };
        let invalid = (!a.names.contains(&draft.archetype)).then(|| {
            (
                "archetype",
                "Choose one of the starters Boris lists.".to_string(),
            )
        });
        if let Err((field, e)) = invalid.map_or(draft.check(), Err) {
            let mut spec = self
                .new_workspace_form(&a, Some(&draft), None)
                .error_on(field, e);
            spec.id = ADOPT_NEW_DIALOG.into();
            spec.title = format!("Adopt {} into a new workspace", run_id);
            spec.context = Some(run_id);
            self.dialogs.push(spec);
            return;
        }
        self.new_parent = Some(draft.parent.clone());
        let creation = WorkspaceCreation::new(draft);
        self.register_status_operation(
            creation.operation,
            crate::status::StatusOperationScope::Shell,
        );
        self.create_cancel = Some(creation.cancel.clone());
        self.create_status_operation = Some(creation.operation);
        self.dialogs.push(
            DialogSpec::new(
                CREATING,
                "Adopting into a new workspace",
                DialogKind::Progress(Progress {
                    label: format!(
                        "boris init {} --type {}, then the migration content",
                        creation.draft.name, creation.draft.archetype
                    ),
                    permille: None,
                }),
            )
            .cancel("Cancel"),
        );
        self.apply(Intent::AdoptRun(AdoptionRequest {
            run_id,
            target: AdoptionTarget::NewWorkspace(creation),
        }));
    }

    pub(crate) fn new_workspace_answer(&mut self, answer: &DialogAnswer) {
        if answer.action.is_none() {
            return;
        }
        if self.create_cancel.is_some() {
            self.outcome_status("A workspace is already being created.");
            return;
        }
        let Ok(a) = self.archetypes.clone() else {
            return;
        };
        let text = |k: &str| answer.text(k).unwrap_or_default().trim().to_string();
        let draft = NewWorkspace {
            parent: PathBuf::from(text("parent")),
            name: text("name"),
            archetype: text("archetype"),
        };
        let invalid = (!a.names.contains(&draft.archetype)).then(|| {
            (
                "archetype",
                "Choose one of the starters Boris lists.".to_string(),
            )
        });
        if let Err((field, e)) = invalid.map_or(draft.check(), Err) {
            let spec = self
                .new_workspace_form(&a, Some(&draft), None)
                .error_on(field, e);
            self.dialogs.push(spec);
            return;
        }
        self.new_parent = Some(draft.parent.clone());
        let creation = WorkspaceCreation::new(draft);
        self.register_status_operation(
            creation.operation,
            crate::status::StatusOperationScope::Shell,
        );
        self.create_cancel = Some(creation.cancel.clone());
        self.create_status_operation = Some(creation.operation);
        self.dialogs.push(
            DialogSpec::new(
                CREATING,
                "Creating workspace",
                DialogKind::Progress(Progress {
                    label: format!(
                        "boris init {} --type {}",
                        creation.draft.name, creation.draft.archetype
                    ),
                    permille: None,
                }),
            )
            .cancel("Cancel"),
        );
        self.requests.push(ShellRequest::CreateWorkspace(creation));
    }

    /// Dismissing creation progress cancels the operation. The worker
    /// token is shared with cv-engine; the completion path also checks it
    /// because a fast init can finish before the kill lands.
    pub(crate) fn cancel_workspace_creation(&mut self) {
        if let Some(cancel) = &self.create_cancel {
            cancel.cancel();
            if let Some(operation) = self.create_status_operation {
                self.set_status_notice(StatusNotice::operation_progress(
                    operation,
                    "Cancelling workspace creation…",
                ));
            }
        }
    }

    /// Refuse an accepted creation before its worker starts. The model does
    /// not know the composition root's reason; it owns only the lifecycle:
    /// end the operation, retire the progress dialog, and return the filled
    /// form with the refusal.
    pub fn refuse_workspace_creation(&mut self, creation: WorkspaceCreation, reason: String) {
        if self
            .create_cancel
            .as_ref()
            .is_some_and(|c| *c == creation.cancel)
        {
            self.create_cancel = None;
            self.create_status_operation = None;
        }
        self.dialogs.close(CREATING);
        self.set_status_notice(StatusNotice::operation_outcome(
            creation.operation,
            format!("Workspace creation did not start: {reason}"),
        ));
        if let Ok(a) = self.archetypes.clone() {
            let spec = self.new_workspace_form(&a, Some(&creation.draft), Some(reason));
            self.dialogs.push(spec);
        }
    }

    pub(crate) fn notice(&mut self, n: ShellNotice) {
        self.notice_inner(n);
        self.reclamp_rows();
    }

    fn notice_inner(&mut self, n: ShellNotice) {
        self.bump_list_revision();
        match n {
            ShellNotice::Archetypes(a) => self.archetypes = a,
            ShellNotice::Adopted {
                run_id,
                cancel,
                operation,
                result,
            } => {
                // Adoption and ordinary creation can overlap. Only the
                // notice carrying the live creation's exact token may
                // complete that dialog/token state; foreign adoption
                // outcomes are status/refresh facts only.
                let owns_creation = self
                    .create_cancel
                    .as_ref()
                    .is_some_and(|live| *live == cancel);
                if owns_creation {
                    self.create_cancel = None;
                    self.create_status_operation = None;
                    self.dialogs.close(CREATING);
                }
                match result {
                    Ok(report) if report.new_workspace => {
                        self.set_status_notice(StatusNotice::operation_outcome(
                            operation,
                            adoption_status(&run_id, &report),
                        ));
                        self.requests
                            .push(ShellRequest::OpenWorkspace(report.workspace));
                    }
                    Ok(report) => {
                        // The operation outcome lands first; reloading the
                        // mailbox is bookkeeping and cannot replace it.
                        self.set_status_notice(StatusNotice::operation_outcome(
                            operation,
                            adoption_status(&run_id, &report),
                        ));
                        if self
                            .registry
                            .index_of(crate::modules::migrate::ID)
                            .is_some()
                        {
                            self.run_command(crate::modules::migrate::REFRESH);
                        }
                    }
                    Err(e) => {
                        // Cancellation framing comes from terminal-time error
                        // evidence, never the cancel token's later drain-time
                        // state: pressing cancel after a refusal was produced
                        // must not rewrite that refusal. Engine cancellations
                        // arrive as EngineError::Cancelled's text; adoption's
                        // own phase checkpoints carry the richer prefix.
                        let text = if let Some(rest) = e.strip_prefix("adoption cancelled") {
                            format!("adoption of {run_id} cancelled{rest}")
                        } else if let Some(rest) = e.strip_prefix("cancelled;") {
                            format!("adoption of {run_id} cancelled;{rest}")
                        } else {
                            format!("adoption of {run_id} refused: {e}")
                        };
                        self.set_status_notice(StatusNotice::operation_outcome(operation, text));
                    }
                }
            }
            ShellNotice::Created { creation, result } => {
                let cancelled = creation.cancel.is_cancelled();
                if self
                    .create_cancel
                    .as_ref()
                    .is_some_and(|c| *c == creation.cancel)
                {
                    self.create_cancel = None;
                    self.create_status_operation = None;
                }
                self.dialogs.close(CREATING);
                let operation = creation.operation;
                if cancelled {
                    self.set_status_notice(StatusNotice::operation_outcome(
                        operation,
                        "Workspace creation cancelled.",
                    ));
                    return;
                }
                let draft = creation.draft;
                match (result, self.archetypes.clone()) {
                    (Ok(root), _) => {
                        self.set_status_notice(StatusNotice::operation_outcome(
                            operation,
                            "Workspace created; opening it now.",
                        ));
                        self.requests.push(ShellRequest::OpenWorkspace(root));
                    }
                    (Err(e), Ok(a)) => {
                        self.set_status_notice(StatusNotice::operation_outcome(
                            operation,
                            format!("Workspace creation failed: {e}"),
                        ));
                        let spec = self.new_workspace_form(&a, Some(&draft), Some(e));
                        self.dialogs.push(spec);
                    }
                    (Err(e), Err(_)) => {
                        self.set_status_notice(StatusNotice::operation_outcome(operation, e));
                    }
                }
            }
            ShellNotice::ImportStarted { requested, job } => {
                if self.session.workspace.as_ref() != Some(&job.workspace) {
                    return;
                }
                let Some(i) = self.registry.index_of(crate::modules::migrate::ID) else {
                    return;
                };
                let intents = self
                    .registry
                    .entry_mut(i)
                    .and_then(|m| {
                        m.import_handoff()
                            .map(|port| port.import_started(&requested, &job))
                    })
                    .unwrap_or_default();
                for it in intents {
                    self.apply(it);
                }
            }
            ShellNotice::LinkAuditEvidence {
                workspace,
                run_id,
                findings,
            } => {
                if self.session.workspace.as_ref() != Some(&workspace) {
                    return;
                }
                if let Some(i) = self.registry.index_of(crate::modules::audit::ID)
                    && let Some(port) = self
                        .registry
                        .entry_mut(i)
                        .and_then(|m| m.link_audit_evidence())
                {
                    port.merge_link_audit(&run_id, &findings);
                }
            }
            ShellNotice::ContentAuditStarted { requested, job } => {
                if self.session.workspace.as_ref() != Some(&job.workspace) {
                    return;
                }
                if let Some(i) = self.registry.index_of(crate::modules::audit::ID)
                    && let Some(port) = self
                        .registry
                        .entry_mut(i)
                        .and_then(|m| m.content_audit_evidence())
                {
                    port.content_audit_started(&requested, &job);
                }
                self.set_status_notice(StatusNotice::operation_progress(
                    job.operation,
                    format!("content audit {} is running", job.run_id),
                ));
            }
            ShellNotice::ContentAuditFinished {
                job,
                actual_run_id: _,
                summary,
            } => {
                if self.session.workspace.as_ref() != Some(&job.workspace) {
                    self.bookkeeping_status(
                        "content audit finished for a workspace that is no longer open",
                    );
                    return;
                }
                if let Some(i) = self.registry.index_of(crate::modules::audit::ID)
                    && let Some(port) = self
                        .registry
                        .entry_mut(i)
                        .and_then(|m| m.content_audit_evidence())
                {
                    port.content_audit_finished(&job, &summary);
                }
                self.record_shell_event(cv_core::events::shell::ShellEvent::ContentAuditRun(
                    summary.clone(),
                ));
                self.set_status_notice(StatusNotice::operation_outcome(
                    job.operation,
                    content_audit_terminal_text(&summary),
                ));
            }
            ShellNotice::ContentAuditEvidence {
                workspace,
                evidence,
            } => {
                if self.session.workspace.as_ref() != Some(&workspace) {
                    return;
                }
                if let Some(i) = self.registry.index_of(crate::modules::audit::ID)
                    && let Some(port) = self
                        .registry
                        .entry_mut(i)
                        .and_then(|m| m.content_audit_evidence())
                {
                    port.merge_content_audit(evidence);
                }
            }
            ShellNotice::ImportFinished {
                job,
                actual_run_id,
                result,
            } => {
                // Validate applicability before touching anything: a
                // completion belongs to exactly one operation in exactly
                // one workspace, and a foreign or stale completion must not
                // close the active cancellation control.
                if self.session.workspace.as_ref() != Some(&job.workspace) {
                    // A foreign completion is ambient evidence for a workspace the
                    // user is not looking at. It must not consume the foreground
                    // operation of the workspace that is open now.
                    self.bookkeeping_status(format!(
                        "{} finished for a workspace that is no longer open",
                        job.phase.label()
                    ));
                    return;
                }
                let Some(i) = self.registry.index_of(crate::modules::migrate::ID) else {
                    return;
                };
                // The requested id is only the wizard's stale candidate after
                // collision retargeting. Module completion reads the claimed
                // run identity; before a successful claim there is no truer id
                // than the request.
                let completion_job = match &actual_run_id {
                    Some(actual) => {
                        let mut job = job.clone();
                        job.run_id = actual.clone();
                        job
                    }
                    None => job.clone(),
                };
                let intents = self
                    .registry
                    .entry_mut(i)
                    .and_then(|m| {
                        m.import_handoff()
                            .map(|port| port.import_finished(&completion_job))
                    })
                    .unwrap_or_default();
                for it in intents {
                    self.apply_operation_intent(it, job.operation);
                }
                if i == self.active {
                    self.revalidate_selection();
                }
                if let Err(e) = result {
                    // The worker's exact recording error is the terminal
                    // fact. Module completion may have closed the operation
                    // first, so fall back to an immediate outcome rather
                    // than dropping the detail with the dead token.
                    let text = format!("{} could not be recorded: {e}", job.phase.label());
                    if !self.set_status_notice(StatusNotice::operation_outcome(
                        job.operation,
                        text.clone(),
                    )) {
                        self.set_status_notice(StatusNotice::outcome(text));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
