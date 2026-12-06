//! Research (L6) scenes: empty inbox, promote flow, promote without a
//! content writer (degraded).

use cv_core::engine::{Fingerprint, PageDraft, WriteOutcome};
use cv_core::sys::{Hash, Timestamp};
use cv_model::modules::research;
use cv_model::workbench::Workbench;
use cv_notes::{
    Capture, Format, MemoryPort, Notebook, OliverRender, Provenance, Record, Research,
    ResearchPort, Target,
};

/// Production Oliver adapter. The tool is located and version-gated once on
/// the workspace-open worker; absence or pin mismatch is carried as the
/// renderer's honest terminal error instead of falling back to another binary.
pub struct ProductionOliver(Result<cv_engine::oliver::Oliver, String>);

impl ProductionOliver {
    pub fn new(outcome: Result<cv_engine::oliver::Oliver, cv_engine::oliver::OliverError>) -> Self {
        Self(outcome.map_err(|e| e.to_string()))
    }
}

impl OliverRender for ProductionOliver {
    fn render(&self, format: Format, source: &str) -> Result<String, String> {
        self.0.as_ref().map_err(Clone::clone).and_then(|o| {
            o.render(format.oliver_from(), source)
                .map_err(|e| e.to_string())
        })
    }
}

/// Deterministic scene renderer replaying the real captured Oliver contract
/// fixtures. This is UI evidence only; production uses `ProductionOliver`.
struct SceneOliver;

impl OliverRender for SceneOliver {
    fn render(&self, format: Format, _source: &str) -> Result<String, String> {
        let name = format.oliver_from();
        std::fs::read_to_string(
            cv_fixtures::fixtures_root().join(format!("research/oliver/{name}.html")),
        )
        .map_err(|e| format!("scene Oliver fixture missing: {e}"))
    }
}

/// Scene-only writer: accepts drafts with a fixed fingerprint so the
/// golden is deterministic. Real promotion goes through the engine's
/// staged write (`cv_notes::disk::DiskPort::with_writer`).
struct SceneWriter(MemoryPort);

impl ResearchPort for SceneWriter {
    fn now(&self) -> Timestamp {
        self.0.now()
    }
    fn commit(&mut self, rec: &Record) -> Result<(), String> {
        self.0.commit(rec)
    }
    fn commit_provenance(&mut self, p: &Provenance) -> Result<(), String> {
        self.0.commit_provenance(p)
    }
    fn write_page(&mut self, _: &PageDraft) -> Option<Result<WriteOutcome, String>> {
        Some(Ok(WriteOutcome::Written {
            fingerprint: Fingerprint {
                sha256: Hash([0; 32]),
                mtime: Timestamp(0),
            },
        }))
    }
    fn describe(&self) -> String {
        "scene writer".into()
    }
}

fn seeded() -> (MemoryPort, Notebook) {
    let mut r = Research::new(Notebook::default(), MemoryPort::default());
    let note = r
        .capture(
            Capture::Url {
                url: "https://example.org/graphs".into(),
                title: Some("Graphs".into()),
            },
            Some("Field notes: graph-first research"),
        )
        .expect("seed");
    r.edit(
        &note,
        None,
        Some("Parents shape the nav forest.\n\nNotes stay in .cv/."),
    )
    .expect("seed");
    r.tag(&note, "research").expect("seed");
    let idea = r
        .capture(
            Capture::Idea {
                text: "Backlinks resolve at read time".into(),
            },
            None,
        )
        .expect("seed");
    r.link(&idea, Target::Note(note.clone())).expect("seed");
    r.capture(
        Capture::Selection {
            text: "Provenance never goes in frontmatter".into(),
            source: Some("AGENTS.md".into()),
        },
        None,
    )
    .expect("seed");
    r.file(&idea, "graphs").expect("seed");
    (r.port, r.notebook)
}

fn open(wb: &mut Workbench, port: Box<dyn ResearchPort>, nb: Notebook) {
    research::install_renderer(Box::new(SceneOliver));
    research::install(port, nb);
    *wb = crate::init();
    crate::boot(wb);
    wb.run_command("shell.goto.research");
}

pub fn empty(wb: &mut Workbench) {
    open(wb, Box::new(MemoryPort::default()), Notebook::default());
}

fn promote_with(wb: &mut Workbench, port: impl FnOnce(MemoryPort) -> Box<dyn ResearchPort>) {
    let (mem, nb) = seeded();
    open(wb, port(mem), nb);
    wb.set_nav("all");
    wb.select_key("note-0001");
    wb.run_command("research.promote");
}

/// The seeded notebook with the first note selected, nothing run yet.
pub fn notes(wb: &mut Workbench) {
    let (mem, nb) = seeded();
    open(wb, Box::new(SceneWriter(mem)), nb);
    wb.set_nav("all");
    wb.select_key("note-0001");
}

pub fn promote(wb: &mut Workbench) {
    promote_with(wb, |m| Box::new(SceneWriter(m)));
}

pub fn degraded(wb: &mut Workbench) {
    promote_with(wb, |m| Box::new(m));
}

fn formatted(format: cv_notes::Format) -> impl Fn(&mut Workbench) {
    move |wb| {
        let mut r = Research::new(Notebook::default(), MemoryPort::default());
        let source = std::fs::read_to_string(
            cv_fixtures::fixtures_root()
                .join(format!("research/oliver/{}.in", format.oliver_from())),
        )
        .expect("Oliver scene input fixture");
        let id = r
            .capture_note(
                format!("{} note", format.oliver_from()),
                source,
                format,
                Vec::new(),
            )
            .expect("seed formatted note");
        open(wb, Box::new(r.port), r.notebook);
        wb.set_nav("all");
        wb.select_key(&id.0);
    }
}

pub fn textile(wb: &mut Workbench) {
    formatted(cv_notes::Format::Textile)(wb)
}

pub fn cooklang(wb: &mut Workbench) {
    formatted(cv_notes::Format::Cooklang)(wb)
}

/// A search with no hits stays explicit: the query mailbox is present with
/// count zero and the outcome names the fallback/index that produced it.
pub fn search_no_results(wb: &mut Workbench) {
    notes(wb);
    wb.run_command("research.search");
    for c in "no such research needle".chars() {
        wb.key(&cv_model::workbench::KeyPress::new(
            cv_model::workbench::KeyInput::Char(c),
        ));
    }
    wb.key(&cv_model::workbench::KeyPress::new(
        cv_model::workbench::KeyInput::Enter,
    ));
}

struct SceneClock;

impl cv_core::sys::Clock for SceneClock {
    fn now(&self) -> Timestamp {
        Timestamp(1_700_000_000_000)
    }
}

/// Research reopened from JSONL truth: the scene seeds once under target/,
/// drops the writer, reopens, and selects the replayed note.
pub fn restart(wb: &mut Workbench) {
    let root = std::path::Path::new("target/scene-research-restart");
    std::fs::create_dir_all(root).expect("scene restart root");
    {
        let (mut r, _) = cv_notes::disk::open(
            root,
            cv_core::id::AccountId("local".into()),
            Box::new(SceneClock),
        )
        .expect("open scene research store");
        if r.notebook.is_empty() {
            r.capture(
                Capture::Idea {
                    text: "restart probe: JSONL truth reopened this note".into(),
                },
                Some("Restarted research note"),
            )
            .expect("seed restart note");
        }
    }
    let (r, report) = cv_notes::disk::open(
        root,
        cv_core::id::AccountId("local".into()),
        Box::new(SceneClock),
    )
    .expect("reopen scene research store");
    assert_eq!(report.rejected, 0);
    let key = r
        .notebook
        .all()
        .first()
        .expect("restart scene note")
        .id
        .0
        .clone();
    open(wb, Box::new(r.port), r.notebook);
    wb.set_nav("all");
    wb.select_key(&key);
}

/// A populated note whose Oliver renderer is absent/mismatched: reading must
/// disclose the tool state and fall back only to source, never parse markup.
pub fn missing_oliver(wb: &mut Workbench) {
    struct Missing;
    impl OliverRender for Missing {
        fn render(&self, _: Format, _: &str) -> Result<String, String> {
            Err("oliver not found (searched 3 locations); pinned oliver 1.3.0 is required".into())
        }
    }
    let (mem, nb) = seeded();
    research::install_renderer_with_state(
        Box::new(Missing),
        research::OliverState::Absent {
            searched: vec![
                "/Applications/Capture Vector.app/Contents/Resources/engines/oliver".into(),
                "/opt/homebrew/bin/oliver".into(),
                "/usr/bin/oliver".into(),
            ],
        },
    );
    research::install(Box::new(SceneWriter(mem)), nb);
    *wb = crate::init();
    crate::boot(wb);
    wb.run_command("shell.goto.research");
    wb.set_nav("all");
    wb.select_key("note-0001");
}
