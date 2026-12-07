use super::*;

#[test]
fn an_open_editor_refuses_workspace_creation_before_init_and_keeps_the_form() {
    let ws = workspace("happy");
    let parent = tempfile::tempdir().unwrap();
    let recent = tempfile::tempdir().unwrap();
    let fake = Fake::new("happy", None);
    let env = fake.env(recent.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);
    cv_app::editor::open_page(&mut wb, ws.path(), "content/index.md").unwrap();
    wb.archetypes = Ok(new_workspace::Archetypes {
        names: vec!["docs".into()],
        default: 0,
    });

    wb.run_command(new_workspace::NEW);
    wb.picked(
        PickPurpose::DialogField {
            dialog: new_workspace::NEW.into(),
            field: 1,
        },
        Some(parent.path().to_path_buf()),
    );
    wb.dialog_field(2, None);
    for c in "blocked-site".chars() {
        wb.key(&KeyPress::new(KeyInput::Char(c)));
    }
    wb.dialog_act("create");
    assert_eq!(
        wb.dialogs.open().map(|d| d.spec.id.as_str()),
        Some(new_workspace::CREATING),
        "creation discloses progress before the composition root refuses it"
    );
    let creation = match wb.requests.pop() {
        Some(ShellRequest::CreateWorkspace(creation)) => creation,
        other => panic!("unexpected request {other:?}"),
    };

    assert!(
        cv_app::new_workspace::create_workspace(&mut wb, creation, &env).is_none(),
        "an editor companion makes the init worker impossible to start honestly"
    );

    let target = parent.path().join("blocked-site");
    assert!(!target.exists(), "boris init never ran for {target:?}");
    assert!(
        !fake.log().lines().any(|l| l.contains("init blocked-site")),
        "the pre-worker refusal must not spawn boris init: {}",
        fake.log()
    );
    assert!(
        !wb.requests
            .iter()
            .any(|r| matches!(r, ShellRequest::OpenWorkspace(_))),
        "the guaranteed-refused workspace switch is never queued: {:?}",
        wb.requests
    );
    let d = wb.dialogs.open().expect("the filled form returns");
    assert_eq!(d.spec.id, new_workspace::NEW);
    assert_eq!(
        d.spec.error.as_deref(),
        Some("close 1 editor window(s) before creating a workspace.")
    );
    assert_eq!(
        wb.chrome.status,
        "Workspace creation did not start: close 1 editor window(s) before creating a workspace."
    );
    assert!(
        wb.session
            .workspace
            .as_deref()
            .unwrap()
            .ends_with(ws.path().file_name().unwrap()),
        "the old workspace remains open"
    );
}
