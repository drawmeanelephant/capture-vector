//! Command palette — verbs live here, not in the rail. Lanes contribute
//! `CommandSpec`s; the shell adds its own `shell.*` verbs.

use crate::adoption::AdoptionRequest;
use crate::dialog::{DialogSpec, Pick};
use crate::status::{StatusOperation, StatusOperationScope};
use cv_core::engine::CancelToken;
use cv_core::events::pages::PagesEvent;
use cv_core::events::shell::DegradedReason;
use serde::Serialize;
use std::path::PathBuf;

/// The next useful step a disabled command can honestly offer. The action
/// is another shell/module command; it never runs the disabled verb itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandAction {
    pub label: String,
    pub command: String,
}

impl CommandAction {
    pub fn new(label: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            command: command.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandSpec {
    /// `<module id>.<verb>`; `shell.*` is reserved for chrome.
    pub id: String,
    pub title: String,
    /// Display hint only (e.g. "mod+k"); binding lives in the shell keymap.
    pub chord: Option<String>,
    /// Why the command can't run now; the palette shows it dimmed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<String>,
    /// The remediation or setup command a disabled row can take the user to,
    /// when one really exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_action: Option<CommandAction>,
}

impl CommandSpec {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            chord: None,
            disabled: None,
            disabled_action: None,
        }
    }
    pub fn chord(mut self, c: &str) -> Self {
        self.chord = Some(c.into());
        self
    }
    pub fn disabled(mut self, why: Option<String>) -> Self {
        self.disabled = why;
        self
    }
    pub fn disabled_action(mut self, action: Option<CommandAction>) -> Self {
        self.disabled_action = action;
        self
    }
}

impl Intent {
    pub fn dialog(spec: DialogSpec) -> Self {
        Self::Dialog(Box::new(spec))
    }

    pub fn outcome(text: impl Into<String>) -> Self {
        Self::Outcome(text.into())
    }

    pub fn progress(text: impl Into<String>) -> Self {
        Self::Progress(text.into())
    }

    pub fn bookkeeping(text: impl Into<String>) -> Self {
        Self::Bookkeeping(text.into())
    }

    pub fn engine_evidence(text: impl Into<String>) -> Self {
        Self::EngineEvidence(text.into())
    }
}

/// One migration-lab execution the shell is asked to run for Migrate.
///
/// The workspace is filled in by the shell when it accepts the intent, so
/// the module remains workspace-agnostic. Input paths are canonicalized and
/// validated inside `cv-engine`; they are never copied into the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPhase {
    Inventory,
    Emit,
    /// One read-only analysis or candidate-producing utility over the
    /// currently open workspace. The composition root supplies its input.
    Utility,
}

impl ImportPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Inventory => "inventory",
            Self::Emit => "import",
            Self::Utility => "utility",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportJob {
    pub workspace: PathBuf,
    pub run_id: String,
    pub mode: String,
    pub phase: ImportPhase,
    /// `(flag, path)` pairs. Only path metadata is transported; contents stay
    /// at the user-selected location.
    pub inputs: Vec<(String, PathBuf)>,
    /// `(flag, value)` scalar pass-through options; empty means lab defaults.
    pub extras: Vec<(String, String)>,
    pub cancel: CancelToken,
    /// Causal shell-status identity for the worker's progress/completion.
    pub operation: StatusOperation,
}

/// The source page family one content-audit run audits. Boris never mixes
/// families in one compile; the worker passes this choice explicitly instead
/// of letting non-Markdown input masquerade as an empty Markdown population.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentAuditPageFamily {
    Markdown,
    Textile,
    Cooklang,
}

/// Which pinned boris-content-audit artifact family the job runs. Poetry and
/// generic have disjoint upstream flags and outputs; the composition root is
/// responsible for never mixing them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentAuditMode {
    Poetry,
    Generic,
}

/// One user-requested content-audit run. The composition root resolves the
/// workspace-owned content root, canonical policy/rule pack, output claim, and
/// delta input; the module remains path-free except for the workspace the shell
/// fills in when it accepts the intent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentAuditJob {
    pub workspace: PathBuf,
    pub mode: ContentAuditMode,
    /// Candidate id; the evidence claim can retarget it on collision.
    pub run_id: String,
    /// `None` resolves the workspace publication profile; `Some` is an
    /// explicit one-family run for a future caller, never a silent default.
    pub page_family: Option<ContentAuditPageFamily>,
    /// Repeatable collection filters in user-supplied order.
    pub collections: Vec<String>,
    /// Stderr transcription choice for the tool run.
    pub quiet: bool,
    pub cancel: CancelToken,
    /// Causal shell-status identity for the worker's progress/completion.
    pub operation: StatusOperation,
}

impl ContentAuditJob {
    pub fn new(run_id: impl Into<String>) -> Self {
        Self {
            workspace: PathBuf::new(),
            mode: ContentAuditMode::Poetry,
            run_id: run_id.into(),
            page_family: None,
            collections: Vec::new(),
            quiet: true,
            cancel: CancelToken::new(),
            operation: StatusOperation::mint(),
        }
    }
}

/// What a module asks the shell to do. Modules emit intents; the shell
/// performs them (UI never spawns, reads stores, or imports lanes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    Degrade(DegradedReason),
    Recover,
    /// A page lifecycle fact the model just performed; committed as a
    /// local envelope so Activity and the journal see it like any event.
    Pages(PagesEvent),
    /// The result of an operation the user asked for.
    Outcome(String),
    /// Live progress of a foreground operation.
    Progress(String),
    /// Refresh or presentation bookkeeping.
    Bookkeeping(String),
    /// Machinery evidence Activity also carries.
    EngineEvidence(String),
    /// Register a long-running operation before any tagged notice can arrive.
    BeginStatusOperation {
        operation: StatusOperation,
        scope: StatusOperationScope,
    },
    /// A classified status notice, used when it carries causal operation identity.
    Status(crate::status::StatusNotice),
    /// Close the open stores, rebuild every SQLite index from `.cv/` JSONL,
    /// and reopen the same workspace.
    RebuildIndexes,
    OpenCompanion {
        key: String,
    },
    /// Open a workspace-root-relative file in the editor. Callers own the
    /// product meaning of the path; confinement stays with the composition root.
    EditWorkspacePath(String),
    MarkDirty,
    /// Activate `module` and select `key`. `nav` names the mailbox to
    /// reveal it in; `None` uses the module's first mailbox.
    Reveal {
        module: String,
        key: String,
        nav: Option<String>,
    },
    /// Put `text` on the system clipboard.
    Copy(String),
    OpenUrl(String),
    /// Show a modal dialog (queued behind an open one); its answer comes
    /// back as the spec's `<module>.<verb>` through `Module::answer`.
    Dialog(Box<DialogSpec>),
    /// Withdraw dialog `id`, open or queued, without an answer.
    CloseDialog(String),
    /// Ask the native picker for a path, answered to `id` under
    /// `dialog::PATH`.
    Pick {
        id: String,
        pick: Pick,
    },
    /// Open the New workspace form for adopting `run_id`, preselecting
    /// the archetype the migration mode suggests when Boris offers it.
    PrepareAdoptNew {
        run_id: String,
        suggested_archetype: Option<String>,
    },
    /// Carry out a validated adoption request in the open workspace.
    AdoptRun(AdoptionRequest),
    /// Run one migration-lab inventory or emit job in the background. The
    /// composition root owns the worker and reports completion as a shell
    /// notice; process execution remains inside `cv-engine`.
    RunImport(ImportJob),
    /// Run one pinned content audit in the background. The composition root
    /// owns workspace/path/policy/evidence resolution and reports terminal
    /// state plus typed evidence as shell notices.
    RunContentAudit(ContentAuditJob),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Palette {
    pub open: bool,
    pub query: String,
    pub cursor: usize,
}

/// Subsequence fuzzy score over `title` and `id`; lower is better. Exact
/// word matches come first; among them, a command whose title is the module
/// navigation for the exact query outranks utility verbs that merely use the
/// module's name, so a broad module query does not default into a side effect.
fn score(query: &str, c: &CommandSpec) -> Option<(u8, u8, usize)> {
    if query.is_empty() {
        return Some((0, 0, 0));
    }
    let q = query.to_lowercase();
    [c.title.to_lowercase(), c.id.to_lowercase()]
        .iter()
        .filter_map(|hay| {
            let mut at = 0usize;
            let mut exact_word = None;
            while let Some(found) = hay[at..].find(q.as_str()) {
                let first = at + found;
                let end = first + q.len();
                let before = first == 0
                    || hay[..first]
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_alphanumeric());
                let after = end == hay.len()
                    || hay[end..]
                        .chars()
                        .next()
                        .is_some_and(|c| !c.is_alphanumeric());
                if before && after {
                    exact_word.get_or_insert(first);
                }
                at = end;
            }
            if let Some(first) = exact_word {
                let q = q.as_str();
                let title = c.title.to_lowercase();
                let id = c.id.to_lowercase();
                let navigational = title == format!("open {q}")
                    || title == format!("go to {q}")
                    || id == format!("shell.goto.{q}")
                    || id == format!("shell.{q}");
                return Some((0, if navigational { 0 } else { 1 }, first));
            }

            let mut pos = 0usize;
            let mut gaps = 0usize;
            let mut first = None;
            for qc in q.chars() {
                let found = hay[pos..].find(qc)?;
                first.get_or_insert(pos + found);
                gaps += found;
                pos += found + qc.len_utf8();
            }
            Some((1, 0, first.unwrap_or(0) + gaps * 2))
        })
        .min()
}

impl Palette {
    /// Maximum hits the shell palette overlay renders; the cursor is
    /// confined to this window so it can never point past the visible rows.
    pub const VISIBLE: usize = 12;

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.query.clear();
        self.cursor = 0;
    }
    pub fn close(&mut self) {
        *self = Self::default();
    }
    /// Ranked matches: by score, then id — deterministic.
    pub fn matches<'a>(&self, cmds: &'a [CommandSpec]) -> Vec<&'a CommandSpec> {
        let mut hits: Vec<_> = cmds
            .iter()
            .filter_map(|c| score(&self.query, c).map(|s| (s, c)))
            .collect();
        if !self.query.is_empty() {
            hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        }
        hits.into_iter().map(|(_, c)| c).collect()
    }
    pub fn type_char(&mut self, ch: char) {
        self.query.push(ch);
        self.cursor = 0;
    }
    pub fn backspace(&mut self) {
        self.query.pop();
        self.cursor = 0;
    }
    /// The hits the shell renders: `matches` clamped to `VISIBLE`.
    pub fn visible<'a>(&self, cmds: &'a [CommandSpec]) -> Vec<&'a CommandSpec> {
        self.matches(cmds).into_iter().take(Self::VISIBLE).collect()
    }
    pub fn move_cursor(&mut self, delta: isize, len: usize) {
        let len = len.min(Self::VISIBLE);
        if len == 0 {
            self.cursor = 0;
            return;
        }
        self.cursor = (self.cursor as isize + delta).rem_euclid(len as isize) as usize;
    }
    pub fn selected<'a>(&self, cmds: &'a [CommandSpec]) -> Option<&'a CommandSpec> {
        self.visible(cmds).get(self.cursor).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmds() -> Vec<CommandSpec> {
        vec![
            CommandSpec::new("shell.theme.toggle", "Toggle light/dark theme"),
            CommandSpec::new("demo.replay", "Replay captured watch session"),
            CommandSpec::new("shell.motion.toggle", "Toggle reduced motion"),
        ]
    }

    #[test]
    fn fuzzy_ranks_and_filters() {
        let c = cmds();
        let mut p = Palette::default();
        p.toggle();
        assert_eq!(p.matches(&c).len(), 3);
        "replay".chars().for_each(|ch| p.type_char(ch));
        let m = p.matches(&c);
        assert_eq!(m[0].id, "demo.replay");
        p.query = "zzz".into();
        assert!(p.matches(&c).is_empty());
    }

    #[test]
    fn exact_word_matches_rank_before_embedded_matches() {
        let cmds = vec![
            CommandSpec::new(
                "doctor.rebuild-index",
                "Rebuild local indexes from .cv JSONL",
            ),
            CommandSpec::new("engine.build", "Boris: Build site"),
        ];
        let mut p = Palette::default();
        "build".chars().for_each(|ch| p.type_char(ch));
        let m = p.matches(&cmds);
        assert_eq!(m[0].id, "engine.build");
    }

    #[test]
    fn cursor_wraps() {
        let mut p = Palette::default();
        p.move_cursor(-1, 3);
        assert_eq!(p.cursor, 2);
        p.move_cursor(1, 3);
        assert_eq!(p.cursor, 0);
    }

    #[test]
    fn cursor_stays_inside_rendered_window() {
        let cmds: Vec<CommandSpec> = (0..20)
            .map(|i| CommandSpec::new(format!("m.{i}"), format!("cmd {i}")))
            .collect();
        let mut p = Palette::default();
        for _ in 0..Palette::VISIBLE + 5 {
            p.move_cursor(1, p.matches(&cmds).len());
        }
        assert!(p.cursor < Palette::VISIBLE);
        assert!(p.visible(&cmds).len() == Palette::VISIBLE);
        assert!(p.selected(&cmds).is_some());
    }
}
