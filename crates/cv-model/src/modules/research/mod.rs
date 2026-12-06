//! Research module (L6): inbox, notebooks, smart mailboxes over the
//! `cv-notes` session. Pure: all persistence and page writes go through
//! the injected `ResearchPort`; this file never touches disk or spawns.

mod filter;

use crate::command::{CommandSpec, Intent};
use crate::dialog::{ActionTone, DialogAnswer, DialogKind, DialogSpec, Field, FileFilter, Pick};
use crate::module::{
    Chip, InspectorModel, Link, Module, ModuleRegistration, ModuleSpec, NavItem, NavModel,
    ReadingLine, ReadingModel, Registry, RowModel, Slot, Tone,
};
use crate::module::{
    CommandPort, DialogPort, EventIngestPort, NounProjectionPort, RowReferencePort,
    SelectionInputPort,
};
use cv_core::engine::WriteOutcome;
use cv_core::events::engine::EngineEvent;
use cv_core::events::{AppEvent, Envelope};
use cv_core::id::{NounId, StableId};
use cv_notes::{
    Capture, CaptureStorage, MemoryPort, Note, Notebook, OliverRender, PromoteSpec, RenderCache,
    Research, ResearchPort, SearchBackend, Target, Triage,
};
use filter::Filter;
use std::cell::RefCell;

pub const ID: &str = "research";
/// Profile input the default promotion plan writes under.
pub const CONTENT_DIR: &str = "content";

type Seed = (Box<dyn ResearchPort>, Notebook, String);
pub type Renderer = Box<dyn OliverRender + Send>;

/// Locate/gate health for the pinned Oliver renderer, as the composition
/// root observed it when the workspace opened. Research owns this state
/// because Oliver is its renderer; Doctor projects the same facts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OliverState {
    /// No workspace is open, so nothing has looked for Oliver.
    #[default]
    NoWorkspace,
    Located {
        version_line: String,
        source: String,
        path: String,
    },
    Absent {
        searched: Vec<String>,
    },
    OverrideMissing {
        path: String,
    },
    Mismatch {
        found: String,
        want: String,
        path: String,
        source: String,
    },
    Invalid {
        path: String,
        raw: String,
        source: String,
    },
    Failed {
        error: String,
    },
}

impl OliverState {
    pub fn needs_recovery(&self) -> bool {
        !matches!(self, Self::NoWorkspace | Self::Located { .. })
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Located { path, .. }
            | Self::OverrideMissing { path }
            | Self::Mismatch { path, .. }
            | Self::Invalid { path, .. } => Some(path),
            _ => None,
        }
    }
}

thread_local! {
    static SEED: RefCell<Option<Seed>> = const { RefCell::new(None) };
    static RENDERER: RefCell<Option<(Renderer, Option<OliverState>)>> = const { RefCell::new(None) };
}

/// Composition-root hook: the next `register` (i.e. `Registry::with_all`)
/// on this thread uses `port` + the notebook replayed from its truth.
pub fn install(port: Box<dyn ResearchPort>, notebook: Notebook) {
    install_in(port, notebook, CONTENT_DIR);
}

/// [`install`] for a profile whose content input is `content_dir`
/// (workspace-relative); promotions are written under it.
pub fn install_in(port: Box<dyn ResearchPort>, notebook: Notebook, content_dir: &str) {
    SEED.with(|s| *s.borrow_mut() = Some((port, notebook, content_dir.into())));
}

/// Install the production or fixture Oliver renderer consumed by the next
/// registration on this thread. Absence is itself a degraded state, so the
/// composition root installs an erroring adapter when the binary is missing.
pub fn install_renderer(renderer: Renderer) {
    RENDERER.with(|r| *r.borrow_mut() = Some((renderer, None)));
}

/// [`install_renderer`] plus the workspace-open locate/gate health Doctor
/// and the recovery action disclose. Production uses this; fixture scenes
/// that replay captures may omit it.
pub fn install_renderer_with_state(renderer: Renderer, state: OliverState) {
    RENDERER.with(|r| *r.borrow_mut() = Some((renderer, Some(state))));
}

pub fn register(r: &mut Registry) {
    let (port, nb, dir) = SEED.with(|s| s.borrow_mut().take()).unwrap_or_else(|| {
        (
            Box::new(MemoryPort::default()),
            Notebook::default(),
            CONTENT_DIR.into(),
        )
    });
    let (renderer, oliver_state) = RENDERER
        .with(|r| r.borrow_mut().take())
        .map(|(renderer, state)| (Some(renderer), state))
        .unwrap_or((None, None));
    let mut m = ResearchModule::new(Research::new(nb, port));
    m.content_dir = dir;
    m.renderer = renderer;
    m.oliver_state = oliver_state;
    r.register(
        ModuleRegistration::new(m)
            .with_event_ingest()
            .with_noun_projection()
            .with_selection_input()
            .with_commands()
            .with_dialogs()
            .with_row_references()
            .build(),
    )
    .expect("research module id is unique");
}

pub struct ResearchModule {
    session: Research<Box<dyn ResearchPort>>,
    /// The selection the shell told us just before a command (the module
    /// grammar passes no key); consumed by that command.
    focus: Option<StableId>,
    filter: Filter,
    promote_error: Option<(StableId, String)>,
    last_build: Option<(String, Tone)>,
    /// Workspace-relative content input promotions write under.
    content_dir: String,
    renderer: Option<Renderer>,
    oliver_state: Option<OliverState>,
    render_cache: RefCell<RenderCache>,
    search: Option<SearchState>,
}

#[derive(Debug, Clone)]
struct SearchState {
    query: String,
    ids: Vec<StableId>,
    backend: SearchBackend,
}

const EMPTY: &str = "research-empty";

impl ResearchModule {
    pub fn new(session: Research<Box<dyn ResearchPort>>) -> Self {
        Self {
            session,
            focus: None,
            filter: Filter::default(),
            promote_error: None,
            last_build: None,
            content_dir: CONTENT_DIR.into(),
            renderer: None,
            oliver_state: None,
            render_cache: RefCell::new(RenderCache::default()),
            search: None,
        }
    }

    fn nb(&self) -> &Notebook {
        &self.session.notebook
    }

    fn notes(&self, nav: Option<&str>) -> Vec<&Note> {
        let nb = self.nb();
        match nav.unwrap_or("inbox") {
            "inbox" => nb.inbox(),
            "all" => nb.all(),
            "filter" => nb.select(&self.filter.predicate()),
            "search" => self
                .search
                .as_ref()
                .map(|s| {
                    s.ids
                        .iter()
                        .filter_map(|id| nb.note(id))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            k => {
                if let Some(name) = k.strip_prefix("nb:") {
                    nb.in_notebook(name)
                } else if let Some(v) = k.strip_prefix("view:") {
                    nb.view(&StableId(v.into()))
                        .map(|v| nb.select(&v.predicate))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn target(&mut self) -> Option<StableId> {
        let focus = self.focus.take();
        focus.filter(|f| self.nb().note(f).is_some())
    }

    fn title_of(&self, id: &StableId) -> String {
        self.nb()
            .note(id)
            .map(|n| n.title.clone())
            .unwrap_or_else(|| id.0.clone())
    }

    fn oliver_needs_recovery(&self) -> bool {
        self.oliver_state
            .as_ref()
            .is_some_and(OliverState::needs_recovery)
    }

    fn with_target(
        &mut self,
        f: impl FnOnce(&mut Self, StableId) -> Result<String, String>,
    ) -> Vec<Intent> {
        let Some(id) = self.target() else {
            return vec![Intent::Outcome("research: no note selected".into())];
        };
        let msg = f(self, id).unwrap_or_else(|e| format!("research: {e}"));
        vec![Intent::Outcome(msg)]
    }

    fn promote(&mut self, id: StableId) -> Result<String, String> {
        let note = self.nb().note(&id).ok_or("unknown note")?;
        let spec = PromoteSpec::for_note(note, &self.content_dir);
        match self.session.promote(&id, &spec) {
            Ok(p) => match p.outcome {
                WriteOutcome::Written { .. } => {
                    self.promote_error = None;
                    Ok(format!(
                        "promoted → {} ({}); boris validate judges it",
                        spec.page.0, p.draft.path
                    ))
                }
                WriteOutcome::StaleBase { .. } => {
                    let e = format!("{} changed on disk; not overwritten", p.draft.path);
                    self.promote_error = Some((id, e.clone()));
                    Err(e)
                }
            },
            Err(e) => {
                let e = format!("promote unavailable: {e}");
                self.promote_error = Some((id, e.clone()));
                Err(e)
            }
        }
    }

    fn capture_file_answer(&mut self, a: &DialogAnswer, image: bool) -> (String, Option<StableId>) {
        let path = a.text("path").unwrap_or_default().trim().to_string();
        let title = a
            .text("title")
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        let alt = a
            .text("alt")
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        let copy = a
            .text("storage")
            .is_some_and(|v| v.starts_with("Confined copy"));
        let storage = if copy {
            CaptureStorage::ConfinedCopy
        } else {
            CaptureStorage::Reference
        };
        match self
            .session
            .capture_file_or_image(&path, image, storage, title.as_deref(), alt)
        {
            Ok(id) => {
                let capture = self
                    .nb()
                    .note(&id)
                    .and_then(|n| n.captures.first())
                    .expect("the committed capture is present");
                let detail = match capture {
                    Capture::File {
                        path,
                        storage,
                        original_path,
                        ..
                    }
                    | Capture::Image {
                        path,
                        storage,
                        original_path,
                        ..
                    } => match storage {
                        CaptureStorage::Reference => {
                            format!("reference recorded: {path}; no bytes copied or fetched")
                        }
                        CaptureStorage::ConfinedCopy => format!(
                            "confined copy written: {path}; original {}",
                            original_path.as_deref().unwrap_or(path)
                        ),
                    },
                    _ => storage.disclosure().into(),
                };
                (format!("captured {} to inbox · {detail}", id.0), Some(id))
            }
            Err(e) => (format!("research: capture refused: {e}"), None),
        }
    }
}

fn line(label: &str, text: impl Into<String>, tone: Tone) -> ReadingLine {
    ReadingLine {
        label: (!label.is_empty()).then(|| label.to_string()),
        text: text.into(),
        tone,
        mono: false,
    }
}

fn mono(label: &str, text: impl Into<String>, tone: Tone) -> ReadingLine {
    ReadingLine {
        mono: true,
        ..line(label, text, tone)
    }
}

impl Module for ResearchModule {
    fn spec(&self) -> ModuleSpec {
        ModuleSpec {
            id: ID,
            title: "Research",
            slot: Slot::Research,
        }
    }

    fn nav(&self) -> NavModel {
        let nb = self.nb();
        let item = |key: String, label: String, count: usize| NavItem {
            key,
            label,
            count: Some(count as u64),
        };
        let mut items = vec![
            item("inbox".into(), "Inbox".into(), nb.inbox().len()),
            item("all".into(), "All notes".into(), nb.len()),
        ];
        for (name, n) in nb.notebooks() {
            items.push(item(format!("nb:{name}"), format!("Notebook · {name}"), n));
        }
        for v in nb.views() {
            items.push(item(
                format!("view:{}", v.id.0),
                format!("Saved · {}", v.name),
                nb.select(&v.predicate).len(),
            ));
        }
        if let Some(s) = &self.search {
            items.push(item(
                "search".into(),
                format!("Search · {}", s.query),
                self.notes(Some("search")).len(),
            ));
        }
        items.push(item(
            "filter".into(),
            format!("Filter · {}", self.filter.label()),
            self.notes(Some("filter")).len(),
        ));
        NavModel { items }
    }

    fn list_len(&self, nav: Option<&str>) -> usize {
        match self.notes(nav).len() {
            0 if nav.unwrap_or("inbox") == "inbox" => 1,
            n => n,
        }
    }

    fn row(&self, nav: Option<&str>, index: usize) -> RowModel {
        let notes = self.notes(nav);
        let Some(n) = notes.get(index) else {
            return RowModel {
                key: EMPTY.into(),
                title: "Inbox zero".into(),
                detail: "Capture with Research: Capture idea (palette)".into(),
                badge: None,
                tone: Tone::Dim,
                rail: None,
                path: false,
            };
        };
        let promoted = self.nb().provenance(&n.id).is_some();
        let kind = n.captures.first().map(Capture::kind).unwrap_or("note");
        let badge = if promoted {
            "promoted".to_string()
        } else {
            match &n.triage {
                Triage::Filed { notebook } => notebook.clone(),
                t => t.label().to_string(),
            }
        };
        RowModel {
            key: n.id.0.clone(),
            title: n.title.clone(),
            detail: format!(
                "{kind} · {}",
                n.body_md
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("")
            ),
            badge: Some(Chip::new(
                badge,
                if promoted { Tone::Ok } else { Tone::Normal },
            )),
            tone: if promoted { Tone::Ok } else { Tone::Normal },
            rail: None,
            path: false,
        }
    }

    /// One `notes` query instead of one per row.
    fn index_of_key(&self, nav: Option<&str>, key: &str) -> Option<usize> {
        let notes = self.notes(nav);
        let empty_inbox = notes.is_empty() && nav.unwrap_or("inbox") == "inbox";
        match notes.iter().position(|n| n.id.0 == key) {
            None if empty_inbox && key == EMPTY => Some(0),
            found => found,
        }
    }

    fn reading(&self, key: &str) -> ReadingModel {
        let nb = self.nb();
        let Some(n) = nb.note(&StableId(key.into())) else {
            return ReadingModel {
                title: "Inbox zero".into(),
                lines: vec![line(
                    "",
                    "Nothing to triage. Captures land here first.",
                    Tone::Dim,
                )],
                ..Default::default()
            };
        };
        let mut lines = Vec::new();
        match &self.renderer {
            Some(renderer) => match self.render_cache.borrow_mut().render(n, renderer.as_ref()) {
                Ok(html) => {
                    lines.push(line(
                        "render",
                        format!(
                            "Oliver {} · authoritative HTML; shown as markup because Capture Vector has no HTML renderer",
                            n.format.oliver_from()
                        ),
                        Tone::Ok,
                    ));
                    lines.extend(html.lines().map(|l| mono("", l, Tone::Normal)));
                }
                Err(e) => {
                    lines.push(line(
                        "render",
                        format!("Oliver unavailable: {e}; showing note source"),
                        Tone::Warn,
                    ));
                    if self.oliver_needs_recovery() {
                        lines.push(line(
                            "recovery",
                            "Open Doctor › Research for renderer health and the exact recovery command; the inspector has an Open Doctor action.",
                            Tone::Warn,
                        ));
                    }
                    lines.extend(n.body_md.lines().map(|l| mono("", l, Tone::Normal)));
                }
            },
            None => {
                lines.push(line(
                    "render",
                    "Oliver renderer not attached; showing note source",
                    Tone::Warn,
                ));
                lines.extend(n.body_md.lines().map(|l| mono("", l, Tone::Normal)));
            }
        }
        for c in &n.captures {
            lines.push(line(
                "capture",
                format!("{} · {}", c.kind(), c.summary()),
                Tone::Dim,
            ));
        }
        for l in nb.outgoing(&n.id) {
            let to = match &l.to {
                Target::Note(t) => format!("note · {}", self.title_of(t)),
                t => format!("{} · {}", t.kind(), t.id().0),
            };
            lines.push(line("link", to, Tone::Normal));
        }
        for l in nb.backlinks(&Target::Note(n.id.clone())) {
            lines.push(line("backlink", self.title_of(&l.from), Tone::Normal));
        }
        if let Some(p) = nb.provenance(&n.id) {
            lines.push(line("promoted", format!("page {}", p.page.0), Tone::Ok));
            lines.push(line("path", p.path.clone(), Tone::Dim));
            for other in nb
                .page_backlinks(&p.page)
                .into_iter()
                .filter(|o| o != &n.id)
            {
                lines.push(line("page backlink", self.title_of(&other), Tone::Normal));
            }
        }
        ReadingModel {
            title: n.title.clone(),
            lines,
            ..Default::default()
        }
    }

    fn inspector(&self, key: &str) -> InspectorModel {
        let nb = self.nb();
        let Some(n) = nb.note(&StableId(key.into())) else {
            return InspectorModel {
                fields: vec![("store".into(), self.session.port.describe())],
                ..Default::default()
            };
        };
        let tags: Vec<&str> = n.tags.iter().map(String::as_str).collect();
        let promotion = match (nb.provenance(&n.id), &self.promote_error) {
            (Some(p), _) => format!("page {}", p.page.0),
            (None, Some((id, e))) if id == &n.id => e.clone(),
            _ => "not promoted".into(),
        };
        let mut fields = vec![
            ("id".into(), n.id.0.clone()),
            ("triage".into(), n.triage.label().into()),
            ("format".into(), n.format.oliver_from().into()),
            ("tags".into(), tags.join(", ")),
            ("captures".into(), n.captures.len().to_string()),
            ("links".into(), n.links.len().to_string()),
            (
                "backlinks".into(),
                nb.backlinks(&Target::Note(n.id.clone())).len().to_string(),
            ),
            ("promotion".into(), promotion),
        ];
        if let Triage::Filed { notebook } = &n.triage {
            fields.insert(2, ("notebook".into(), notebook.clone()));
        }
        if let Some(s) = &n.source_uri {
            fields.push(("source".into(), s.clone()));
        }
        if let (Some(_), Some((b, _))) = (nb.provenance(&n.id), &self.last_build) {
            fields.push(("last build".into(), b.clone()));
        }
        if let Some(s) = &self.search {
            fields.push((
                "search".into(),
                format!("“{}” · {}", s.query, s.backend.label()),
            ));
        }
        fields.push(("store".into(), self.session.port.describe()));
        InspectorModel {
            fields,
            ..Default::default()
        }
    }
}

impl RowReferencePort for ResearchModule {
    fn contains(&self, key: &str) -> bool {
        self.nb().note(&StableId(key.into())).is_some()
    }

    fn link(&self, key: &str) -> Option<Link> {
        self.nb().note(&StableId(key.into()))?;
        self.oliver_needs_recovery().then(|| Link {
            module: crate::modules::doctor::ID,
            key: "research.oliver.status".into(),
            label: "Open Doctor: Oliver recovery".into(),
            nav: Some("research"),
        })
    }

    fn source(&self, _key: &str) -> Option<String> {
        None
    }
}

impl EventIngestPort for ResearchModule {
    fn ingest(&mut self, env: &Envelope) -> bool {
        let AppEvent::Engine(ev) = &env.payload else {
            return false;
        };
        self.last_build = match ev {
            EngineEvent::BuildFinished { pages_written, .. } => {
                Some((format!("ok ({pages_written} pages)"), Tone::Ok))
            }
            EngineEvent::BuildFailed { diagnostics, .. } => {
                let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
                Some((format!("failed {}", codes.join(" ")), Tone::Error))
            }
            _ => return false,
        };
        self.nb().provenance_map().next().is_some()
    }
}

impl NounProjectionPort for ResearchModule {
    fn noun(&self, key: &str) -> Option<NounId> {
        let id = StableId(key.into());
        self.nb().note(&id)?;
        Some(self.nb().noun(&id))
    }
}

impl SelectionInputPort for ResearchModule {
    fn select(&mut self, key: Option<&str>) {
        self.focus = key.map(|k| StableId(k.into()));
    }
}

impl CommandPort for ResearchModule {
    fn commands(&self) -> Vec<CommandSpec> {
        let mut v = vec![
            CommandSpec::new("research.search", "Research: Search notes…"),
            CommandSpec::new("research.capture.idea", "Research: Capture idea"),
            CommandSpec::new("research.capture.url", "Research: Capture URL"),
            CommandSpec::new("research.capture.selection", "Research: Capture selection"),
            CommandSpec::new("research.capture.file", "Research: Capture file"),
            CommandSpec::new("research.capture.image", "Research: Capture image"),
            CommandSpec::new("research.triage.file", "Research: File note (first tag)"),
            CommandSpec::new("research.triage.archive", "Research: Archive note"),
            CommandSpec::new(
                "research.link.recent",
                "Research: Link note to most recent note",
            ),
            CommandSpec::new("research.promote", "Research: Promote note to page"),
        ];
        v.extend(filter::commands());
        v
    }

    fn run(&mut self, command: &str) -> Vec<Intent> {
        let out = self.dispatch(command);
        self.focus = None;
        out
    }
}

impl DialogPort for ResearchModule {
    fn answer(&mut self, command: &str, a: &DialogAnswer) -> Vec<Intent> {
        if a.action.is_none() {
            return Vec::new();
        }
        if command == SEARCH {
            let query = a.text("query").unwrap_or_default().trim().to_string();
            if query.is_empty() {
                return vec![Intent::Outcome("research: search query is empty".into())];
            }
            let result = self.session.search_result(&query);
            let count = result.ids.len();
            let backend = result.backend.label();
            let first = result.ids.first().cloned();
            self.search = Some(SearchState {
                query: query.clone(),
                ids: result.ids,
                backend: result.backend,
            });
            let mut out = vec![Intent::Outcome(format!(
                "search “{query}”: {count} result(s) via {backend}"
            ))];
            if let Some(id) = first {
                out.push(Intent::Reveal {
                    module: ID.into(),
                    key: id.0,
                    nav: Some("search".into()),
                });
            }
            return out;
        }
        let (msg, reveal) = match command {
            CAPTURE => {
                let text = a.text("text").unwrap_or_default().trim().to_string();
                if text.is_empty() {
                    return vec![Intent::dialog(
                        capture_prompt("")
                            .error_on("text", "Type the idea, or press Escape to cancel."),
                    )];
                }
                match self.session.capture(Capture::Idea { text }, None) {
                    Ok(id) => (format!("captured {} to inbox", id.0), Some(id)),
                    Err(e) => (format!("research: {e}"), None),
                }
            }
            CAPTURE_URL => {
                let url = a.text("url").unwrap_or_default().trim().to_string();
                if url.is_empty() {
                    ("research: URL is empty".into(), None)
                } else {
                    let title = a
                        .text("title")
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map(str::to_string);
                    match self.session.capture(Capture::Url { url, title }, None) {
                        Ok(id) => (
                            format!(
                                "captured {} to inbox · URL recorded only; no network fetch",
                                id.0
                            ),
                            Some(id),
                        ),
                        Err(e) => (format!("research: {e}"), None),
                    }
                }
            }
            CAPTURE_SELECTION => {
                let text = a.text("text").unwrap_or_default().trim().to_string();
                if text.is_empty() {
                    ("research: selection text is empty".into(), None)
                } else {
                    let source = a
                        .text("source")
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map(str::to_string);
                    match self
                        .session
                        .capture(Capture::Selection { text, source }, None)
                    {
                        Ok(id) => (
                            format!("captured {} to inbox · selection recorded", id.0),
                            Some(id),
                        ),
                        Err(e) => (format!("research: {e}"), None),
                    }
                }
            }
            CAPTURE_FILE => self.capture_file_answer(a, false),
            CAPTURE_IMAGE => self.capture_file_answer(a, true),
            ARCHIVE => {
                let Some(id) = a.context.clone().map(StableId) else {
                    return Vec::new();
                };
                match self.session.archive(&id) {
                    Ok(_) => (format!("archived {}", id.0), None),
                    Err(e) => (format!("research: {e}"), None),
                }
            }
            filter::BUILD => match self.filter.answer(a, &mut self.session) {
                Ok(msg) => (msg, None),
                Err(e) => return vec![Intent::dialog(self.filter.form(Some(a), Some(e)))],
            },
            _ => (format!("unknown answer {command}"), None),
        };
        let mut out = vec![Intent::Outcome(msg)];
        if let Some(id) = reveal {
            out.push(Intent::Reveal {
                module: ID.into(),
                key: id.0,
                nav: Some("inbox".into()),
            });
        }
        out
    }
}

const SEARCH: &str = "research.search";
const CAPTURE: &str = "research.capture.idea";
const CAPTURE_URL: &str = "research.capture.url";
const CAPTURE_SELECTION: &str = "research.capture.selection";
const CAPTURE_FILE: &str = "research.capture.file";
const CAPTURE_IMAGE: &str = "research.capture.image";
const ARCHIVE: &str = "research.triage.archive";

fn form(id: &str, title: &str, fields: Vec<Field>, submit: &str) -> DialogSpec {
    DialogSpec::new(id, title, DialogKind::Form(fields))
        .cancel("Cancel")
        .action("capture", submit, ActionTone::Primary)
}

fn search_prompt() -> DialogSpec {
    DialogSpec::new(
        SEARCH,
        "Search notes",
        DialogKind::Prompt(
            Field::text("query", "Query", "")
                .placeholder("words in title, body, or tags")
                .hint("Uses the attached FTS5 index; without one, an explicitly disclosed in-memory scan runs newest-first."),
        ),
    )
    .cancel("Cancel")
    .action("search", "Search", ActionTone::Primary)
}

fn capture_url_form() -> DialogSpec {
    form(
        CAPTURE_URL,
        "Capture URL",
        vec![
            Field::text("url", "URL", "")
                .placeholder("https://…")
                .hint("Recorded as a reference only; Capture Vector never fetches it."),
            Field::text("title", "Title (optional)", ""),
        ],
        "Capture URL",
    )
}

fn capture_selection_form() -> DialogSpec {
    form(
        CAPTURE_SELECTION,
        "Capture selection",
        vec![
            Field::text("text", "Selection", "").placeholder("Selected text"),
            Field::text("source", "Source (optional)", "")
                .hint("A URI or local citation; recording it performs no fetch."),
        ],
        "Capture selection",
    )
}

fn storage_field() -> Field {
    Field::choice(
        "storage",
        "Storage",
        &[
            "Reference original path",
            "Confined copy into .cv/research/attachments",
        ],
        0,
    )
    .hint("Reference records only the local path. Confined copy reads the selected file and writes bytes only inside .cv/research/attachments/.")
}

fn capture_path_form(image: bool) -> DialogSpec {
    let (id, title, label, pick) = if image {
        (
            CAPTURE_IMAGE,
            "Capture image",
            "Image",
            Pick::File(vec![FileFilter::new(
                "Images",
                &["png", "jpg", "jpeg", "gif", "webp", "svg"],
            )]),
        )
    } else {
        (CAPTURE_FILE, "Capture file", "File", Pick::File(Vec::new()))
    };
    let mut fields = vec![
        Field::path("path", label, "", pick)
            .hint("Choose or type a local path; network URLs are rejected and never fetched."),
        Field::text("title", "Title (optional)", ""),
        storage_field(),
    ];
    if image {
        fields.push(Field::text("alt", "Alt text (optional)", ""));
    }
    form(id, title, fields, title)
}

fn capture_prompt(text: &str) -> DialogSpec {
    DialogSpec::new(
        CAPTURE,
        "Capture idea",
        DialogKind::Prompt(
            Field::text("text", "Idea", text)
                .placeholder("What is the idea?")
                .hint("It lands in the inbox; triage it later."),
        ),
    )
    .cancel("Cancel")
    .action("capture", "Capture", ActionTone::Primary)
}

impl ResearchModule {
    fn dispatch(&mut self, command: &str) -> Vec<Intent> {
        let verb = command.strip_prefix("research.").unwrap_or(command);
        if verb == "filter.build" {
            return vec![Intent::dialog(self.filter.form(None, None))];
        }
        if let Some(f) = verb.strip_prefix("filter.") {
            let msg = self.filter.run(f, &mut self.session);
            return vec![Intent::Outcome(msg)];
        }
        match verb {
            "search" => vec![Intent::dialog(search_prompt())],
            "capture.idea" => vec![Intent::dialog(capture_prompt(""))],
            "capture.url" => vec![Intent::dialog(capture_url_form())],
            "capture.selection" => vec![Intent::dialog(capture_selection_form())],
            "capture.file" => vec![Intent::dialog(capture_path_form(false))],
            "capture.image" => vec![Intent::dialog(capture_path_form(true))],
            "triage.file" => self.with_target(|m, id| {
                let nb = m.nb().note(&id).and_then(|n| n.tags.iter().next().cloned());
                let nb = nb.unwrap_or_else(|| "unsorted".into());
                m.session.file(&id, &nb).map_err(|e| e.to_string())?;
                Ok(format!("filed {} → {nb}", id.0))
            }),
            "triage.archive" => {
                let Some(id) = self.target() else {
                    return vec![Intent::Outcome("research: no note selected".into())];
                };
                let title = self.title_of(&id);
                vec![Intent::dialog(
                    DialogSpec::new(ARCHIVE, "Archive note?", DialogKind::Confirm)
                        .body(format!(
                            "“{title}” leaves the inbox. It stays in All notes and in the journal."
                        ))
                        .context(id.0)
                        .cancel("Cancel")
                        .action("archive", "Archive", ActionTone::Primary),
                )]
            }
            "link.recent" => self.with_target(|m, id| {
                let other = m
                    .nb()
                    .all()
                    .into_iter()
                    .find(|n| n.id != id)
                    .map(|n| n.id.clone());
                let other = other.ok_or("no other note to link")?;
                let l = m
                    .session
                    .link(&id, Target::Note(other.clone()))
                    .map_err(|e| e.to_string())?;
                Ok(format!("linked {} → {} ({})", id.0, other.0, l.0))
            }),
            "promote" => self.with_target(Self::promote),
            _ => vec![Intent::Outcome(format!("unknown command {command}"))],
        }
    }
}

#[cfg(test)]
mod tests;
