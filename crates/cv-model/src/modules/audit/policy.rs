use super::AuditModule;
use crate::command::Intent;
use crate::dialog::{ActionTone, DialogAnswer, DialogKind, DialogSpec, FileFilter, Pick};
use crate::module::{DialogPort, PageRecord};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const POLICY_PATH: &str = ".cv/content-audit-policy.json";
pub const POLICY_SETUP: &str = "audit.policy.setup";
pub const POLICY_IMPORT: &str = "audit.policy.import";
pub const RUN_CONTENT_AUDIT: &str = "audit.content.run";
pub const RUN_CONTENT_AUDIT_SCOPED: &str = "audit.content.run_scoped";
pub const OPEN_CONTENT_AUDIT_REPORT: &str = "audit.content.open_report";
pub const CANCEL_CONTENT_AUDIT: &str = "audit.content.cancel";
pub const CONTENT_AUDIT_COLLECTIONS: &str = "audit.content.collections";
pub const EMPTY_STARTER_POLICY: &str = "{\n  \"schema_version\": 1,\n  \"eligible_collections\": {},\n  \"poetry_collections\": {}\n}\n";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PolicyFileState {
    NoWorkspace,
    #[default]
    Absent,
    Unusable {
        reason: String,
    },
    Present {
        bytes: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyStatus {
    pub path: String,
    pub state: PolicyFileState,
}

impl PolicyStatus {
    pub fn new(state: PolicyFileState) -> Self {
        Self {
            path: POLICY_PATH.into(),
            state,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ContentAuditToolState {
    #[default]
    NoWorkspace,
    Ready {
        source: String,
    },
    Absent {
        reason: String,
    },
    Mismatch {
        found: String,
        want: String,
    },
    Failed {
        reason: String,
    },
}

/// Product-facing summary of the newest content-audit evidence the
/// composition root knows about. It is evidence metadata only; report
/// semantics remain in the typed schema-v2 mirror.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LatestContentAudit {
    pub run_id: String,
    pub lifecycle: String,
    pub report_state: String,
    pub terminal: String,
    pub detail: String,
    pub evidence_path: Option<String>,
    pub report_path: Option<String>,
    pub stderr_path: Option<String>,
    pub page_family: String,
    pub collections: Vec<String>,
    pub policy_digest: Option<String>,
    pub scope: Option<String>,
    pub records: Option<u64>,
    pub exceptions: Option<u64>,
    pub missing_coverage: Option<u64>,
    pub malformed_records: Option<u64>,
    pub delta_basis: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContentAuditControl {
    pub tool: ContentAuditToolState,
    pub latest: Option<LatestContentAudit>,
    pub scan_error: Option<String>,
}

pub trait ContentAuditPolicyPort {
    fn status(&mut self) -> Result<PolicyStatus, String>;
    fn create_starter(&mut self) -> Result<PolicyStatus, String>;
    fn import(&mut self, source: &Path) -> Result<PolicyStatus, String>;
    /// Composition-root evidence for command enablement and the latest run.
    /// Implementations may cache it; workers hand fresher terminal state back
    /// through the shell notice path.
    fn control(&mut self) -> ContentAuditControl {
        ContentAuditControl::default()
    }
}

#[derive(Debug, Default)]
pub struct MemoryPolicyPort {
    pub state: PolicyFileState,
    pub creates: usize,
    pub imports: Vec<PathBuf>,
    pub control: ContentAuditControl,
}

impl MemoryPolicyPort {
    fn write(&mut self, source: Option<&Path>) -> Result<PolicyStatus, String> {
        match self.state {
            PolicyFileState::NoWorkspace => {
                Err("no workspace is open; the policy was not created".into())
            }
            PolicyFileState::Absent => {
                self.creates += usize::from(source.is_none());
                if let Some(source) = source {
                    self.imports.push(source.to_path_buf());
                }
                self.state = PolicyFileState::Present {
                    bytes: EMPTY_STARTER_POLICY.len() as u64,
                };
                self.status()
            }
            PolicyFileState::Unusable { .. } | PolicyFileState::Present { .. } => Err(format!(
                "{POLICY_PATH} already exists; policy creation is no-clobber"
            )),
        }
    }
}

impl ContentAuditPolicyPort for MemoryPolicyPort {
    fn status(&mut self) -> Result<PolicyStatus, String> {
        Ok(PolicyStatus::new(self.state.clone()))
    }

    fn create_starter(&mut self) -> Result<PolicyStatus, String> {
        self.write(None)
    }

    fn import(&mut self, source: &Path) -> Result<PolicyStatus, String> {
        self.write(Some(source))
    }

    fn control(&mut self) -> ContentAuditControl {
        self.control.clone()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PolicyCollectionHints {
    pub markdown_collections: Vec<String>,
    pub root_level_collections: Vec<String>,
    pub textile_pages: usize,
    pub cooklang_pages: usize,
}

pub fn collection_hints(pages: &[PageRecord]) -> PolicyCollectionHints {
    let mut collections = BTreeSet::new();
    let mut root = BTreeSet::new();
    let mut textile = 0;
    let mut cooklang = 0;
    for page in pages {
        let path = page.path.as_str();
        if path.ends_with(".textile") {
            textile += 1;
            continue;
        }
        if path.ends_with(".cook") {
            cooklang += 1;
            continue;
        }
        if !(path.ends_with(".md") || path.ends_with(".mdx")) {
            continue;
        }
        match path.split_once('/') {
            Some((first, _)) if !first.is_empty() => {
                collections.insert(first.to_string());
            }
            _ => {
                root.insert(path.to_string());
            }
        }
    }
    PolicyCollectionHints {
        markdown_collections: collections.into_iter().collect(),
        root_level_collections: root.into_iter().collect(),
        textile_pages: textile,
        cooklang_pages: cooklang,
    }
}

fn preview(values: &[String], limit: usize) -> String {
    let shown: Vec<_> = values.iter().take(limit).cloned().collect();
    let extra = values.len().saturating_sub(shown.len());
    if extra == 0 {
        shown.join(", ")
    } else {
        format!("{} (+{extra} more)", shown.join(", "))
    }
}

pub fn policy_explanation(status: &PolicyStatus, hints: &PolicyCollectionHints) -> String {
    let mut out = format!("Canonical policy: {}\n\n", status.path);
    match &status.state {
        PolicyFileState::NoWorkspace => out.push_str(
            "No workspace is open. Nothing was created or run. Open a workspace before setting up its local editorial policy.\n\n",
        ),
        PolicyFileState::Absent => out.push_str(
            "State: absent. Nothing is audited without a policy, and Capture Vector never creates or edits this file as a side effect of running an audit. An empty starter is an intentional zero-population policy, never a clean pass.\n\n",
        ),
        PolicyFileState::Unusable { reason } => out.push_str(&format!(
            "State: unavailable before spawn ({reason}). This local boundary refusal means nothing ran. It is distinct from a malformed policy: JSON and schema validity are judged only by boris-content-audit after spawn.\n\n",
        )),
        PolicyFileState::Present { bytes } => out.push_str(&format!(
            "State: present, regular, and readable ({bytes} bytes). Capture Vector does not parse or validate its JSON. If boris-content-audit rejects it, that is exit-4 malformed-policy evidence: no new report is produced, and any older report remains old evidence rather than this run's result.\n\n",
        )),
    }
    out.push_str(
        "The policy is app-owned under .cv and is local to this checkout because .cv is gitignored by default. Copy it deliberately if it should be shared. Creation and import are explicit, atomic, no-clobber actions and never start an audit.\n\n",
    );
    if hints.markdown_collections.is_empty() {
        out.push_str("Workspace collection hints: none visible in the current Boris snapshot.");
    } else {
        out.push_str(&format!(
            "Workspace collection hints (authoring aids only, not inferred editorial roles): {}",
            preview(&hints.markdown_collections, 12)
        ));
    }
    if !hints.root_level_collections.is_empty() {
        out.push_str(&format!(
            "\nRoot-level Markdown files use exact upstream collection keys: {}",
            preview(&hints.root_level_collections, 8)
        ));
    }
    let other = hints.textile_pages + hints.cooklang_pages;
    if other > 0 {
        out.push_str(&format!(
            "\n{other} textile/cook page(s) are outside a Markdown audit family and are not audited by it."
        ));
    }
    out
}

impl AuditModule {
    pub(super) fn policy_setup(&mut self) -> Vec<Intent> {
        let status = match self.policy.status() {
            Ok(status) => status,
            Err(e) => {
                return vec![Intent::outcome(format!(
                    "content-audit policy state is unavailable: {e}"
                ))];
            }
        };
        self.policy_status = status.clone();
        let body = policy_explanation(&status, &collection_hints(&self.snap.pages));
        let mut spec = DialogSpec::new(POLICY_SETUP, "Content-audit policy", DialogKind::Confirm)
            .body(body)
            .cancel("Close");
        match status.state {
            PolicyFileState::Absent => {
                spec = spec
                    .action("create", "Create empty starter policy", ActionTone::Primary)
                    .action("import", "Import existing policy…", ActionTone::Ghost);
            }
            PolicyFileState::Present { .. } => {
                spec = spec.action("open", "Open policy in editor", ActionTone::Primary);
            }
            PolicyFileState::NoWorkspace | PolicyFileState::Unusable { .. } => {}
        }
        vec![Intent::dialog(spec)]
    }

    pub(super) fn policy_write_result(
        &mut self,
        result: Result<PolicyStatus, String>,
        verb: &str,
    ) -> Vec<Intent> {
        match result {
            Ok(status) => {
                self.policy_status = status.clone();
                vec![
                    Intent::outcome(format!(
                        "{verb} {}; opening it for editing. The policy is local to this checkout.",
                        status.path
                    )),
                    Intent::EditWorkspacePath(status.path),
                ]
            }
            Err(e) => vec![Intent::outcome(format!(
                "content-audit policy was not written: {e}"
            ))],
        }
    }

    pub(crate) fn tool_ready(&self) -> Result<(), String> {
        match &self.control.tool {
            ContentAuditToolState::NoWorkspace => Err("open a workspace first".into()),
            ContentAuditToolState::Ready { .. } => Ok(()),
            ContentAuditToolState::Absent { reason } => Err(reason.clone()),
            ContentAuditToolState::Mismatch { found, want } => {
                Err(format!("boris-content-audit is {found}; pinned {want}"))
            }
            ContentAuditToolState::Failed { reason } => Err(reason.clone()),
        }
    }

    pub(crate) fn run_unavailable(&self) -> Option<String> {
        if self.running.is_some() {
            return Some("finish or cancel the content audit already running".into());
        }
        if let Err(reason) = self.tool_ready() {
            return Some(reason);
        }
        match self.policy_status.state {
            PolicyFileState::Present { .. } => None,
            PolicyFileState::NoWorkspace => Some("open a workspace first".into()),
            PolicyFileState::Absent => Some(format!(
                "set up {POLICY_PATH} first; without a policy nothing is audited"
            )),
            PolicyFileState::Unusable { ref reason } => Some(reason.clone()),
        }
    }

    pub(crate) fn start_content_audit(&mut self, collections: Vec<String>) -> Vec<Intent> {
        if let Some(why) = self.run_unavailable() {
            return vec![Intent::Outcome(format!(
                "content audit is unavailable: {why}"
            ))];
        }
        let sequence = self.next_run_sequence;
        self.next_run_sequence += 1;
        let mut job = crate::command::ContentAuditJob::new(format!("content-audit-{sequence}"));
        job.collections = collections;
        job.quiet = true;
        self.running = Some(job.clone());
        vec![
            Intent::BeginStatusOperation {
                operation: job.operation,
                scope: crate::status::StatusOperationScope::Workspace,
            },
            Intent::RunContentAudit(job),
        ]
    }

    pub(crate) fn scoped_dialog(&mut self) -> Vec<Intent> {
        if let Some(why) = self.run_unavailable() {
            return vec![Intent::Outcome(format!(
                "content audit is unavailable: {why}"
            ))];
        }
        vec![Intent::dialog(
            DialogSpec::new(
                CONTENT_AUDIT_COLLECTIONS,
                "Run content audit with collections",
                DialogKind::Prompt(
                    crate::dialog::Field::text("collections", "Collections", "")
                        .placeholder("haikus, lorelog")
                        .hint("Optional comma-separated collection filters. Empty audits the whole eligible policy population."),
                ),
            )
            .body("Collection filters narrow this run only. A scoped report never fixes findings from a different population.")
            .action("run", "Run audit", ActionTone::Primary)
            .cancel("Cancel"),
        )]
    }

    pub(crate) fn open_latest_report(&self) -> Vec<Intent> {
        let Some(latest) = &self.control.latest else {
            return vec![Intent::Outcome(
                "no completed content-audit report is available".into(),
            )];
        };
        let Some(path) = &latest.report_path else {
            return vec![Intent::Outcome(format!(
                "content audit {} has no complete report.v2.json to open",
                latest.run_id
            ))];
        };
        vec![Intent::EditWorkspacePath(path.clone())]
    }

    pub(crate) fn cancel_content_audit(&mut self) -> Vec<Intent> {
        let Some(job) = &self.running else {
            return vec![Intent::Outcome("no content audit is running".into())];
        };
        job.cancel.cancel();
        vec![Intent::progress(format!(
            "cancelling content audit {}…",
            job.run_id
        ))]
    }
}

impl DialogPort for AuditModule {
    fn answer(&mut self, command: &str, answer: &DialogAnswer) -> Vec<Intent> {
        if let Some(intents) = self.answer_filter(command, answer) {
            return intents;
        }
        if command == POLICY_SETUP {
            return match answer.action.as_deref() {
                Some("create") => {
                    let result = self.policy.create_starter();
                    self.policy_write_result(result, "Created empty starter policy")
                }
                Some("import") => vec![Intent::Pick {
                    id: POLICY_IMPORT.into(),
                    pick: Pick::File(vec![FileFilter::new("JSON policy", &["json"])]),
                }],
                Some("open") => vec![Intent::EditWorkspacePath(POLICY_PATH.into())],
                _ => Vec::new(),
            };
        }
        if command == CONTENT_AUDIT_COLLECTIONS {
            if !answer.is("run") {
                return Vec::new();
            }
            let raw = answer.text("collections").unwrap_or_default();
            let collections: Vec<String> = raw
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect();
            return self.start_content_audit(collections);
        }
        if command == POLICY_IMPORT {
            if !answer.is(crate::dialog::PATH) {
                return Vec::new();
            }
            let Some(path) = answer.text(crate::dialog::PATH).map(PathBuf::from) else {
                return vec![Intent::outcome("no policy file was selected")];
            };
            let result = self.policy.import(&path);
            return self.policy_write_result(result, "Imported content-audit policy");
        }
        Vec::new()
    }
}
