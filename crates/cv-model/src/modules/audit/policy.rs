use super::AuditModule;
use crate::command::Intent;
use crate::dialog::{ActionTone, DialogAnswer, DialogKind, DialogSpec, FileFilter, Pick};
use crate::module::{DialogPort, PageRecord};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const POLICY_PATH: &str = ".cv/content-audit-policy.json";
pub const POLICY_SETUP: &str = "audit.policy.setup";
pub const POLICY_IMPORT: &str = "audit.policy.import";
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

pub trait ContentAuditPolicyPort {
    fn status(&mut self) -> Result<PolicyStatus, String>;
    fn create_starter(&mut self) -> Result<PolicyStatus, String>;
    fn import(&mut self, source: &Path) -> Result<PolicyStatus, String>;
}

#[derive(Debug, Default)]
pub struct MemoryPolicyPort {
    pub state: PolicyFileState,
    pub creates: usize,
    pub imports: Vec<PathBuf>,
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
            Ok(status) => vec![
                Intent::outcome(format!(
                    "{verb} {}; opening it for editing. The policy is local to this checkout.",
                    status.path
                )),
                Intent::EditWorkspacePath(status.path),
            ],
            Err(e) => vec![Intent::outcome(format!(
                "content-audit policy was not written: {e}"
            ))],
        }
    }
}

impl DialogPort for AuditModule {
    fn answer(&mut self, command: &str, answer: &DialogAnswer) -> Vec<Intent> {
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
