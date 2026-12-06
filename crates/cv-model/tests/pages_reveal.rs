use cv_core::engine::{Fingerprint, MoveOutcome, PageDraft, PageMove, RemoveOutcome, WriteOutcome};
use cv_core::sys::{Hash, Timestamp};
use cv_model::dialog::{DialogKind, Input};
use cv_model::module::{PageRecord, ProjectSnapshot, Registry};
use cv_model::modules::pages::install_in;
use cv_model::modules::pages::port::{PagesPort, Source};
use cv_model::workbench::{ShellRequest, Workbench};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Default)]
struct Memory {
    files: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
struct MemoryPages(Rc<RefCell<Memory>>);

fn fingerprint() -> Fingerprint {
    Fingerprint {
        sha256: Hash([0; 32]),
        mtime: Timestamp(0),
    }
}

impl PagesPort for MemoryPages {
    fn read(&self, path: &str) -> Result<Source, String> {
        self.0
            .borrow()
            .files
            .get(path)
            .map(|text| Source {
                text: text.clone(),
                base: fingerprint(),
            })
            .ok_or_else(|| format!("{path} no longer exists"))
    }

    fn write(&mut self, draft: &PageDraft) -> Result<WriteOutcome, String> {
        let mut files = self.0.borrow_mut();
        if draft.base.is_none() && files.files.contains_key(&draft.path) {
            return Ok(WriteOutcome::StaleBase {
                found: fingerprint(),
            });
        }
        files.files.insert(draft.path.clone(), draft.body.clone());
        Ok(WriteOutcome::Written {
            fingerprint: fingerprint(),
        })
    }

    fn remove(&mut self, path: &str, _base: Fingerprint) -> Result<RemoveOutcome, String> {
        if self.0.borrow_mut().files.remove(path).is_some() {
            Ok(RemoveOutcome::Removed)
        } else {
            Err(format!("{path} no longer exists"))
        }
    }

    fn rename(&mut self, mv: &PageMove) -> Result<MoveOutcome, String> {
        let mut files = self.0.borrow_mut();
        if !files.files.contains_key(&mv.from) {
            return Ok(MoveOutcome::SourceStale {
                found: fingerprint(),
            });
        }
        if files.files.contains_key(&mv.to) {
            return Ok(MoveOutcome::TargetExists {
                found: fingerprint(),
            });
        }
        files.files.remove(&mv.from);
        files.files.insert(mv.to.clone(), mv.body.clone());
        Ok(MoveOutcome::Moved {
            fingerprint: fingerprint(),
        })
    }
}

fn page(path: &str, id: &str, title: &str) -> PageRecord {
    PageRecord {
        path: path.into(),
        id: id.into(),
        title: title.into(),
        explicit_id: true,
        ..Default::default()
    }
}

fn snapshot(pages: Vec<PageRecord>, epoch: u64) -> ProjectSnapshot {
    ProjectSnapshot {
        epoch,
        pages,
        ..Default::default()
    }
}

fn set_text(wb: &mut Workbench, field: usize, value: &str) {
    let d = wb.dialogs.open_mut().expect("dialog open");
    match &mut d.spec.kind {
        DialogKind::Form(fields) => {
            let Input::Text { value: v, .. } = &mut fields[field].input else {
                panic!("field {field} is not text")
            };
            *v = value.into();
        }
        other => panic!("unexpected dialog kind {other:?}"),
    }
}

fn workbench() -> Workbench {
    install_in(Box::new(MemoryPages::default()), "content");
    let mut wb = Workbench::new(Registry::with_all());
    wb.session.workspace = Some(PathBuf::from("/workspace"));
    wb.load_snapshot(&snapshot(vec![page("index.md", "index", "Index")], 1));
    let activity = wb
        .registry
        .index_of("activity")
        .expect("activity registered");
    wb.activate(activity);
    wb
}

fn create_page(wb: &mut Workbench, title: &str, path: &str) {
    wb.run_command("pages.new");
    set_text(wb, 0, title);
    set_text(wb, 2, path);
    wb.dialog_act("create");
}

fn active_is_pages(wb: &Workbench) -> bool {
    wb.registry
        .get(wb.active)
        .is_some_and(|m| m.spec().id == "pages")
}

#[test]
fn successful_creation_reveals_the_page_and_requests_its_editor() {
    let mut wb = workbench();
    create_page(&mut wb, "Created", "created.md");

    assert!(active_is_pages(&wb));
    assert_eq!(wb.selected_key(), Some("created.md"));
    assert!(
        wb.requests.contains(&ShellRequest::EditWorkspacePath(
            "content/created.md".into()
        )),
        "{:?}",
        wb.requests
    );
}

#[test]
fn a_stale_projection_does_not_lose_the_created_pages_pending_reveal() {
    let mut wb = workbench();
    create_page(&mut wb, "Created", "created.md");
    assert_eq!(wb.selected_key(), Some("created.md"));

    wb.load_snapshot(&snapshot(vec![page("index.md", "index", "Index")], 2));
    assert_ne!(wb.selected_key(), Some("created.md"));

    wb.load_snapshot(&snapshot(
        vec![
            page("index.md", "index", "Index"),
            page("created.md", "created", "Created"),
        ],
        3,
    ));
    assert!(active_is_pages(&wb));
    assert_eq!(wb.selected_key(), Some("created.md"));
}

#[test]
fn a_duplicate_stable_id_still_reveals_the_created_path() {
    let mut wb = workbench();
    wb.load_snapshot(&snapshot(
        vec![
            page("alpha.md", "created", "Existing"),
            page("index.md", "index", "Index"),
        ],
        2,
    ));
    create_page(&mut wb, "Same", "created.md");

    assert_eq!(wb.selected_key(), Some("created.md"));
}

#[test]
fn validation_failure_does_not_reveal_or_open_an_editor() {
    let mut wb = workbench();
    create_page(&mut wb, "Invalid", "../invalid.md");

    let activity = wb
        .registry
        .index_of("activity")
        .expect("activity registered");
    assert_eq!(wb.active, activity);
    assert_eq!(wb.selected_key(), None);
    assert!(wb.dialogs.open().is_some_and(|d| d.spec.error.is_some()));
    assert!(
        !wb.requests
            .iter()
            .any(|r| matches!(r, ShellRequest::EditWorkspacePath(_))),
        "{:?}",
        wb.requests
    );
}

#[test]
fn cancelling_creation_does_not_reveal_or_open_an_editor() {
    let mut wb = workbench();
    wb.run_command("pages.new");
    set_text(&mut wb, 0, "Cancelled");
    set_text(&mut wb, 2, "cancelled.md");
    wb.dialog_cancel();

    let activity = wb
        .registry
        .index_of("activity")
        .expect("activity registered");
    assert_eq!(wb.active, activity);
    assert_eq!(wb.selected_key(), None);
    assert!(
        !wb.requests
            .iter()
            .any(|r| matches!(r, ShellRequest::EditWorkspacePath(_))),
        "{:?}",
        wb.requests
    );
}
