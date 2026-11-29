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
    fn check(&self) -> Result<(), String> {
        let n = self.name.as_str();
        if n.is_empty() {
            return Err("Name the new folder.".into());
        }
        if n == "." || n == ".." || n.contains(['/', '\\']) || n.starts_with('-') {
            return Err("The folder name must be one plain name, not a path or a flag.".into());
        }
        if !self.parent.is_absolute() {
            return Err("Choose a location for the new folder.".into());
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
#[derive(Debug, Clone, PartialEq, Eq)]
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
                self.workspace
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
        let invalid = (!a.names.contains(&draft.archetype))
            .then(|| "Choose one of the starters Boris lists.".to_string());
        if let Err(e) = invalid.map_or(draft.check(), Err) {
            let mut spec = self.new_workspace_form(&a, Some(&draft), Some(e));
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
        let invalid = (!a.names.contains(&draft.archetype))
            .then(|| "Choose one of the starters Boris lists.".to_string());
        if let Err(e) = invalid.map_or(draft.check(), Err) {
            let spec = self.new_workspace_form(&a, Some(&draft), Some(e));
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

    pub(crate) fn notice(&mut self, n: ShellNotice) {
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
                if self.workspace.as_ref() != Some(&job.workspace) {
                    return;
                }
                let Some(i) = self.registry.index_of(crate::modules::migrate::ID) else {
                    return;
                };
                let intents = self
                    .registry
                    .get_mut(i)
                    .map(|m| m.import_started(&requested, &job))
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
                if self.workspace.as_ref() != Some(&workspace) {
                    return;
                }
                if let Some(i) = self.registry.index_of(crate::modules::audit::ID)
                    && let Some(m) = self.registry.get_mut(i)
                {
                    m.merge_link_audit(&run_id, &findings);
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
                if self.workspace.as_ref() != Some(&job.workspace) {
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
                    .get_mut(i)
                    .map(|m| m.import_finished(&completion_job))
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
mod tests {
    use super::*;
    use crate::dialog::{DialogKind, Value};
    use crate::module::Registry;
    use crate::workbench::{KeyInput, KeyPress};

    /// A parent path valid for the host running the test. The form accepts
    /// native absolute paths; rooted-but-prefixless Unix syntax is not an
    /// absolute Windows path and must stay invalid there.
    fn parent() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\home\me")
        } else {
            PathBuf::from("/home/me")
        }
    }

    fn wb() -> Workbench {
        let mut wb = Workbench::new(Registry::default());
        wb.archetypes = Ok(Archetypes {
            names: vec!["docs".into(), "garden".into()],
            default: 0,
        });
        wb.new_parent = Some(parent());
        wb
    }

    fn take_creation(wb: &mut Workbench) -> WorkspaceCreation {
        match wb.requests.pop() {
            Some(ShellRequest::CreateWorkspace(creation)) => creation,
            other => panic!(
                "expected one create-workspace request, got {other:?}; remaining {:?}",
                wb.requests
            ),
        }
    }

    fn typed(wb: &mut Workbench, s: &str) {
        for c in s.chars() {
            wb.key(&KeyPress::new(KeyInput::Char(c)));
        }
    }

    /// Open the form, pick garden, tab to the name and type it.
    fn fill(wb: &mut Workbench, name: &str) {
        let mut press = KeyPress::new(KeyInput::Command('n'));
        press.modifiers.shift = true;
        wb.key(&press);
        wb.key(&KeyPress::new(KeyInput::Down));
        wb.key(&KeyPress::new(KeyInput::Tab));
        wb.key(&KeyPress::new(KeyInput::Tab));
        typed(wb, name);
    }

    #[test]
    fn the_chord_opens_a_form_with_the_listed_archetypes_and_a_default_location() {
        let mut wb = wb();
        let mut press = KeyPress::new(KeyInput::Command('n'));
        press.modifiers.shift = true;
        wb.key(&press);
        let d = wb.dialogs.open().expect("form open");
        assert_eq!(d.spec.id, NEW);
        let DialogKind::Form(fields) = &d.spec.kind else {
            panic!("{:?}", d.spec.kind)
        };
        assert_eq!(fields[0].value(), Value::Choice("docs".into()));
        assert_eq!(
            fields[1].value(),
            Value::Path(parent().display().to_string())
        );
    }

    #[test]
    fn create_asks_the_root_to_run_init_and_shows_progress() {
        let mut wb = wb();
        fill(&mut wb, "notes");
        wb.key(&KeyPress::new(KeyInput::Enter));
        let draft = NewWorkspace {
            parent: parent(),
            name: "notes".into(),
            archetype: "garden".into(),
        };
        let creation = take_creation(&mut wb);
        assert_eq!(creation.draft, draft);
        assert!(!creation.cancel.is_cancelled());
        assert_eq!(wb.dialogs.open().unwrap().spec.id, CREATING);

        wb.notice(ShellNotice::Created {
            creation,
            result: Ok(draft.target()),
        });
        assert!(!wb.dialogs.is_open());
        assert_eq!(
            wb.requests.last(),
            Some(&ShellRequest::OpenWorkspace(parent().join("notes")))
        );
    }

    #[test]
    fn dismissing_progress_cancels_init_and_success_cannot_force_open() {
        let mut wb = wb();
        fill(&mut wb, "notes");
        wb.key(&KeyPress::new(KeyInput::Enter));
        let creation = take_creation(&mut wb);
        assert!(wb.dialogs.open().is_some_and(|d| d.spec.id == CREATING));

        wb.dialog_cancel();
        assert!(creation.cancel.is_cancelled());
        assert_eq!(wb.status, "Cancelling workspace creation…");

        wb.notice(ShellNotice::Created {
            creation,
            result: Ok(parent().join("notes")),
        });
        assert!(
            !wb.requests
                .iter()
                .any(|r| matches!(r, ShellRequest::OpenWorkspace(_))),
            "success after dismissal must not force-open: {:?}",
            wb.requests
        );
        assert!(!wb.dialogs.is_open());
        assert_eq!(wb.status, "Workspace creation cancelled.");
        assert!(wb.create_cancel.is_none());
    }

    #[test]
    fn a_refusal_returns_to_the_filled_form_with_its_reason() {
        let mut wb = wb();
        fill(&mut wb, "notes");
        wb.key(&KeyPress::new(KeyInput::Enter));
        let creation = take_creation(&mut wb);
        wb.notice(ShellNotice::Created {
            creation,
            result: Err("target directory is not empty".into()),
        });
        let d = wb.dialogs.open().unwrap();
        assert_eq!(d.spec.id, NEW);
        assert_eq!(
            d.spec.error.as_deref(),
            Some("target directory is not empty")
        );
        assert_eq!(d.fields()[0].value(), Value::Choice("garden".into()));
        assert_eq!(d.fields()[2].value(), Value::Text("notes".into()));
        assert!(wb.requests.is_empty());
    }

    #[test]
    fn a_path_or_empty_name_is_asked_again_without_running_init() {
        for name in ["", "a/b", "..", "-x"] {
            let mut wb = wb();
            fill(&mut wb, name);
            wb.key(&KeyPress::new(KeyInput::Enter));
            assert!(wb.requests.is_empty(), "{name:?}");
            let d = wb.dialogs.open().unwrap();
            assert!(d.spec.error.is_some(), "{name:?}");
        }
    }

    #[test]
    fn without_an_engine_the_command_is_disabled_and_says_why() {
        let mut wb = wb();
        wb.notice(ShellNotice::Archetypes(Err("boris not found".into())));
        let cmd = wb.commands().into_iter().find(|c| c.id == NEW).unwrap();
        assert_eq!(cmd.disabled.as_deref(), Some("boris not found"));
        wb.run_command(NEW);
        assert!(!wb.dialogs.is_open());
        assert_eq!(wb.status, "New workspace is unavailable: boris not found");
    }

    #[test]
    fn a_foreign_adoption_failure_cannot_close_an_unrelated_creation() {
        let mut wb = wb();
        fill(&mut wb, "notes");
        wb.key(&KeyPress::new(KeyInput::Enter));
        let creation = take_creation(&mut wb);
        let token = creation.cancel.clone();
        assert!(wb.dialogs.open().is_some_and(|d| d.spec.id == CREATING));

        // Existing-workspace adoption can overlap an ordinary creation;
        // its failure is a different operation and must not complete it.
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Shell);
        wb.notice(ShellNotice::Adopted {
            run_id: "unrelated-existing-adoption".into(),
            cancel: CancelToken::new(),
            operation,
            result: Err("adoption collision".into()),
        });

        assert!(
            wb.create_cancel.as_ref().is_some_and(|c| *c == token),
            "an unrelated adoption failure must not clear the live creation token"
        );
        assert!(
            wb.dialogs.open().is_some_and(|d| d.spec.id == CREATING),
            "an unrelated adoption failure must not close creation progress"
        );
    }

    #[test]
    fn a_foreign_adoption_success_cannot_close_an_unrelated_creation() {
        let mut wb = wb();
        fill(&mut wb, "notes");
        wb.key(&KeyPress::new(KeyInput::Enter));
        let creation = take_creation(&mut wb);
        let token = creation.cancel.clone();
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Shell);
        wb.notice(ShellNotice::Adopted {
            run_id: "unrelated-existing-adoption".into(),
            cancel: CancelToken::new(),
            operation,
            result: Ok(crate::adoption::AdoptionReport {
                workspace: PathBuf::from("/elsewhere"),
                files_written: 3,
                pages: 2,
                assets: 1,
                markdown_writes: 0,
                skipped_collisions: 0,
                destination: "content/imported/site".into(),
                validate: ExitClass::Ok,
                build: Some(ExitClass::Ok),
                new_workspace: false,
            }),
        });

        assert!(wb.create_cancel.as_ref().is_some_and(|c| *c == token));
        assert!(wb.dialogs.open().is_some_and(|d| d.spec.id == CREATING));
        assert_eq!(
            wb.status,
            "adopted 2 pages and 1 asset from unrelated-existing-adoption into content/imported/site"
        );
    }

    #[test]
    fn adoption_completion_status_states_pages_assets_and_destination() {
        let report = crate::adoption::AdoptionReport {
            workspace: PathBuf::from("/site"),
            files_written: 3,
            pages: 2,
            assets: 1,
            markdown_writes: 0,
            skipped_collisions: 0,
            destination: "content/imported/site".into(),
            validate: ExitClass::Ok,
            build: Some(ExitClass::Ok),
            new_workspace: false,
        };
        assert_eq!(
            adoption_status("20261127-hugo", &report),
            "adopted 2 pages and 1 asset from 20261127-hugo into content/imported/site"
        );
    }

    #[test]
    fn adoption_completion_discloses_validation_failure_and_the_skipped_build() {
        let report = crate::adoption::AdoptionReport {
            workspace: PathBuf::from("/site"),
            files_written: 3,
            pages: 2,
            assets: 1,
            markdown_writes: 0,
            skipped_collisions: 0,
            destination: "content/imported/site".into(),
            validate: ExitClass::ContentFailure,
            build: None,
            new_workspace: false,
        };
        assert_eq!(
            adoption_status("20261127-hugo", &report),
            "adopted 2 pages and 1 asset from 20261127-hugo into content/imported/site · validation failed and the build did not run · see Activity"
        );
    }

    #[test]
    fn adoption_completion_discloses_build_failure() {
        let report = crate::adoption::AdoptionReport {
            workspace: PathBuf::from("/site"),
            files_written: 3,
            pages: 2,
            assets: 1,
            markdown_writes: 0,
            skipped_collisions: 0,
            destination: "content/imported/site".into(),
            validate: ExitClass::Ok,
            build: Some(ExitClass::ContentFailure),
            new_workspace: false,
        };
        assert_eq!(
            adoption_status("20261127-hugo", &report),
            "adopted 2 pages and 1 asset from 20261127-hugo into content/imported/site · the build failed · see Activity"
        );
    }

    #[test]
    fn in_place_adoption_status_discloses_collision_skips() {
        let report = crate::adoption::AdoptionReport {
            workspace: PathBuf::from("/site"),
            files_written: 8,
            pages: 0,
            assets: 4,
            markdown_writes: 4,
            skipped_collisions: 6,
            destination: "content".into(),
            validate: ExitClass::Ok,
            build: Some(ExitClass::Ok),
            new_workspace: false,
        };
        assert_eq!(
            adoption_status("asset-run", &report),
            "applied 4 asset renames and 4 Markdown rewrites from asset-run in content · skipped 6 operations on collisions"
        );
    }

    #[test]
    fn a_matching_adoption_failure_completes_its_own_creation_progress() {
        let mut wb = wb();
        fill(&mut wb, "notes");
        wb.key(&KeyPress::new(KeyInput::Enter));
        let creation = take_creation(&mut wb);
        let token = creation.cancel.clone();
        wb.notice(ShellNotice::Adopted {
            run_id: "matching-adoption".into(),
            cancel: token,
            operation: creation.operation,
            result: Err("adoption collision".into()),
        });

        assert!(wb.create_cancel.is_none());
        assert!(!wb.dialogs.is_open());
        assert_eq!(
            wb.status,
            "adoption of matching-adoption refused: adoption collision"
        );
    }

    #[test]
    fn a_cancelled_adoption_reports_cancellation_not_refusal() {
        let mut wb = wb();
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Shell);
        let cancel = CancelToken::new();
        cancel.cancel();
        wb.notice(ShellNotice::Adopted {
            run_id: "import-1-hugo".into(),
            cancel,
            operation,
            result: Err(
                "adoption cancelled after the content converged; the workspace is adopted but was not opened".into(),
            ),
        });

        assert_eq!(
            wb.status,
            "adoption of import-1-hugo cancelled after the content converged; the workspace is adopted but was not opened"
        );
        assert!(!wb.status.contains("refused"));
    }

    #[test]
    fn a_refused_adoption_still_reports_refusal() {
        let mut wb = wb();
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Shell);
        wb.notice(ShellNotice::Adopted {
            run_id: "import-1-hugo".into(),
            cancel: CancelToken::new(),
            operation,
            result: Err("target directory is not empty".into()),
        });
        assert_eq!(
            wb.status,
            "adoption of import-1-hugo refused: target directory is not empty"
        );
    }

    #[test]
    fn a_later_cancel_does_not_rewrite_an_adoption_refusal() {
        let mut wb = wb();
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Shell);
        let cancel = CancelToken::new();
        // The worker already produced this refusal. Because the notice carries
        // terminal error text, a cancel landing before the shell drains it
        // must not rewrite the refusal into a cancellation.
        cancel.cancel();
        wb.notice(ShellNotice::Adopted {
            run_id: "import-1-hugo".into(),
            cancel,
            operation,
            result: Err("target directory is not empty".into()),
        });
        assert_eq!(
            wb.status,
            "adoption of import-1-hugo refused: target directory is not empty"
        );
    }

    #[test]
    fn an_engine_cancellation_reports_adoption_cancellation_not_refusal() {
        let mut wb = wb();
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Shell);
        wb.notice(ShellNotice::Adopted {
            run_id: "import-1-hugo".into(),
            cancel: CancelToken::new(),
            operation,
            result: Err("cancelled; child process group killed".into()),
        });
        assert_eq!(
            wb.status,
            "adoption of import-1-hugo cancelled; child process group killed"
        );
    }

    #[test]
    fn a_validation_cancellation_reports_adoption_cancellation_not_refusal() {
        let mut wb = wb();
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Shell);
        wb.notice(ShellNotice::Adopted {
            run_id: "import-1-hugo".into(),
            cancel: CancelToken::new(),
            operation,
            result: Err(
                "adoption cancelled during validation; the workspace is adopted but was not opened"
                    .into(),
            ),
        });
        assert_eq!(
            wb.status,
            "adoption of import-1-hugo cancelled during validation; the workspace is adopted but was not opened"
        );
    }

    #[test]
    fn a_retargeted_untracked_completion_uses_the_actual_run_id() {
        use crate::modules::migrate::{self, ImportRun, Imports, MemoryPort, RunStatus};
        let mut collision = ImportRun::new("import-1-hugo", RunStatus::Unfinished);
        collision.mode = "hugo".into();
        let mut actual = ImportRun::new("import-2-hugo", RunStatus::Ok);
        actual.mode = "hugo".into();
        migrate::install(Box::new(MemoryPort {
            imports: Imports {
                runs: vec![collision, actual],
                ..Imports::default()
            },
            records: Vec::new(),
        }));
        let mut wb = Workbench::new(Registry::with_all());
        wb.workspace = Some(PathBuf::from("/current"));
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Workspace);
        wb.notice(ShellNotice::ImportFinished {
            job: crate::command::ImportJob {
                workspace: PathBuf::from("/current"),
                run_id: "import-1-hugo".into(),
                mode: "hugo".into(),
                phase: crate::command::ImportPhase::Emit,
                inputs: Vec::new(),
                extras: Vec::new(),
                cancel: CancelToken::new(),
                operation,
            },
            actual_run_id: Some("import-2-hugo".into()),
            result: Ok(()),
        });

        assert_eq!(wb.status, "Import finished; the run is in Runs");
    }

    #[test]
    fn a_recording_failure_still_discloses_the_workers_error_after_the_module_finished() {
        use crate::modules::migrate::{self, ImportRun, Imports, MemoryPort, RunStatus};
        let mut run = ImportRun::new("import-1-hugo", RunStatus::Ok);
        run.mode = "hugo".into();
        migrate::install(Box::new(MemoryPort {
            imports: Imports {
                runs: vec![run],
                ..Imports::default()
            },
            records: Vec::new(),
        }));
        let mut wb = Workbench::new(Registry::with_all());
        wb.workspace = Some(PathBuf::from("/current"));
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Workspace);
        wb.notice(ShellNotice::ImportFinished {
            job: crate::command::ImportJob {
                workspace: PathBuf::from("/current"),
                run_id: "import-1-hugo".into(),
                mode: "hugo".into(),
                phase: crate::command::ImportPhase::Emit,
                inputs: Vec::new(),
                extras: Vec::new(),
                cancel: CancelToken::new(),
                operation,
            },
            actual_run_id: Some("import-1-hugo".into()),
            result: Err("review log locked".into()),
        });

        // The module's own terminal outcome closed the operation first;
        // the worker's exact error must still land, not die with the token.
        assert_eq!(wb.status, "import could not be recorded: review log locked");
    }

    #[test]
    fn a_foreign_import_completion_never_consumes_the_opening_operation() {
        let mut wb = wb();
        wb.workspace = Some(PathBuf::from("/current"));
        let opening = wb.begin_status_operation();
        assert!(wb.set_status_notice(StatusNotice::operation_progress(
            opening,
            "Opening workspace /current…"
        )));
        let operation = crate::status::StatusOperation::mint();
        wb.register_status_operation(operation, crate::status::StatusOperationScope::Workspace);
        wb.notice(ShellNotice::ImportFinished {
            job: crate::command::ImportJob {
                workspace: PathBuf::from("/foreign"),
                run_id: "foreign-run".into(),
                mode: "hugo-inventory".into(),
                phase: crate::command::ImportPhase::Inventory,
                inputs: Vec::new(),
                extras: Vec::new(),
                cancel: CancelToken::new(),
                operation,
            },
            actual_run_id: Some("foreign-run".into()),
            result: Ok(()),
        });

        assert_eq!(wb.status, "Opening workspace /current…");
        assert!(
            wb.set_status_notice(StatusNotice::terminal_operation_evidence(
                opening,
                "/current · boris/0.9.0 (Path) · watch"
            ))
        );
        assert_eq!(wb.status, "/current · boris/0.9.0 (Path) · watch");
    }

    #[test]
    fn notices_survive_a_project_switch() {
        let mut wb = wb();
        let n = wb.notices();
        wb.reset_project(Registry::default());
        n.send(ShellNotice::Archetypes(Err("gone".into())));
        wb.drain();
        assert_eq!(wb.archetypes, Err("gone".into()));
    }
}
