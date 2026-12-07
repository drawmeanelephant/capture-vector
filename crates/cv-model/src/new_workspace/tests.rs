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
fn a_pre_worker_refusal_ends_progress_and_returns_to_the_filled_form() {
    let mut wb = wb();
    fill(&mut wb, "notes");
    wb.key(&KeyPress::new(KeyInput::Enter));
    let creation = take_creation(&mut wb);
    assert!(wb.dialogs.open().is_some_and(|d| d.spec.id == CREATING));

    wb.refuse_workspace_creation(
        creation,
        "close 1 editor window(s) before creating a workspace.".into(),
    );

    assert!(wb.create_cancel.is_none());
    assert!(
        !wb.requests
            .iter()
            .any(|r| matches!(r, ShellRequest::OpenWorkspace(_))),
        "a refused creation must never queue the guaranteed-refused open: {:?}",
        wb.requests
    );
    let d = wb.dialogs.open().expect("the form asks again");
    assert_eq!(d.spec.id, NEW);
    assert_eq!(
        d.spec.error.as_deref(),
        Some("close 1 editor window(s) before creating a workspace.")
    );
    assert_eq!(d.fields()[0].value(), Value::Choice("garden".into()));
    assert_eq!(d.fields()[2].value(), Value::Text("notes".into()));
    assert_eq!(
        wb.chrome.status,
        "Workspace creation did not start: close 1 editor window(s) before creating a workspace."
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
    assert_eq!(wb.chrome.status, "Cancelling workspace creation…");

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
    assert_eq!(wb.chrome.status, "Workspace creation cancelled.");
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
fn editing_the_judged_field_retires_the_error_other_edits_keep_it() {
    let mut wb = wb();
    fill(&mut wb, "");
    wb.key(&KeyPress::new(KeyInput::Enter));
    let d = wb.dialogs.open().unwrap();
    assert_eq!(d.spec.error.as_deref(), Some("Name the new folder."));

    // A different starter is a different answer, but the missing name
    // is still missing: the verdict stands.
    wb.dialog_field(0, Some(1));
    assert_eq!(
        wb.dialogs.open().unwrap().spec.error.as_deref(),
        Some("Name the new folder.")
    );

    // Typing a valid name retires it, and the next Create runs init.
    wb.dialogs
        .open_mut()
        .unwrap()
        .edit_field_text(2, "notes".into());
    assert!(wb.dialogs.open().unwrap().spec.error.is_none());
    wb.key(&KeyPress::new(KeyInput::Enter));
    let creation = take_creation(&mut wb);
    assert_eq!(creation.draft.name, "notes");
}

#[test]
fn a_picked_location_retires_its_own_error() {
    let mut wb = wb();
    wb.new_parent = Some(PathBuf::from("relative"));
    fill(&mut wb, "notes");
    wb.key(&KeyPress::new(KeyInput::Enter));
    assert_eq!(
        wb.dialogs.open().unwrap().spec.error.as_deref(),
        Some("Choose a location for the new folder.")
    );

    wb.picked(
        crate::dialog::PickPurpose::DialogField {
            dialog: NEW.into(),
            field: 1,
        },
        Some(parent()),
    );
    assert!(wb.dialogs.open().unwrap().spec.error.is_none());
    assert_eq!(
        wb.dialogs.open().unwrap().fields()[1].value(),
        Value::Path(parent().display().to_string())
    );
}

#[test]
fn without_an_engine_the_command_is_disabled_and_says_why() {
    let mut wb = wb();
    wb.notice(ShellNotice::Archetypes(Err("boris not found".into())));
    let cmd = wb.commands().into_iter().find(|c| c.id == NEW).unwrap();
    assert_eq!(cmd.disabled.as_deref(), Some("boris not found"));
    wb.run_command(NEW);
    assert!(!wb.dialogs.is_open());
    assert_eq!(
        wb.chrome.status,
        "New workspace is unavailable: boris not found"
    );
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
        wb.chrome.status,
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
        wb.chrome.status,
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
        wb.chrome.status,
        "adoption of import-1-hugo cancelled after the content converged; the workspace is adopted but was not opened"
    );
    assert!(!wb.chrome.status.contains("refused"));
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
        wb.chrome.status,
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
        wb.chrome.status,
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
        wb.chrome.status,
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
        wb.chrome.status,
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
    wb.session.workspace = Some(PathBuf::from("/current"));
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

    assert_eq!(wb.chrome.status, "Import finished; the run is in Runs");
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
    wb.session.workspace = Some(PathBuf::from("/current"));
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
    assert_eq!(
        wb.chrome.status,
        "import could not be recorded: review log locked"
    );
}

#[test]
fn a_foreign_import_completion_never_consumes_the_opening_operation() {
    let mut wb = wb();
    wb.session.workspace = Some(PathBuf::from("/current"));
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

    assert_eq!(wb.chrome.status, "Opening workspace /current…");
    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            opening,
            "/current · boris/2026.12.0 (Path) · watch"
        ))
    );
    assert_eq!(
        wb.chrome.status,
        "/current · boris/2026.12.0 (Path) · watch"
    );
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
