use cv_model::dialog::{ActionTone, DialogKind, DialogSpec, Field};
use cv_model::module::Registry;
use cv_model::workbench::Workbench;
use cv_widgets::harness::Harness;
use rune::accesskit::{Action, ActionData, Role};

fn harness() -> Harness {
    let mut wb = Workbench::new(Registry::with_all());
    wb.dialogs.push(
        DialogSpec::new(
            "demo.form",
            "Form",
            DialogKind::Form(vec![Field::path(
                "parent",
                "Location",
                "/tmp/start",
                cv_model::dialog::Pick::Folder,
            )]),
        )
        .cancel("Cancel")
        .action("create", "Create", ActionTone::Primary),
    );
    Harness::new(wb)
}

fn form_harness() -> Harness {
    let mut wb = Workbench::new(Registry::with_all());
    wb.dialogs.push(
        DialogSpec::new(
            "demo.form",
            "Form",
            DialogKind::Form(vec![
                Field::text("title", "Title", "").placeholder("Getting Started"),
                Field::choice("parent", "Parent", &["none"], 0),
                Field::text("path", "Path", "").placeholder("guides/new-page.md"),
            ]),
        )
        .cancel("Cancel")
        .action("create", "Create", ActionTone::Primary),
    );
    Harness::new(wb)
}

#[test]
fn clicking_another_dialog_text_field_moves_typing_there() {
    let mut h = form_harness();
    assert!(h.click("dialog-field-title-box"));
    h.key("text:QA Test Page");
    let rect =
        h.rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("dialog-field-path-box"))
            .unwrap()
            .rect;
    let (x, y) = (rect[0] + 12.0, rect[1] - 2.0);
    h.rt.pointer_down(x, y);
    h.rt.pointer_up(x, y);
    for ev in cv_widgets::keys::parse("text:guides/qa-test-page") {
        h.rt.key(ev);
    }
    h.settle();
    h.key("text:.md");

    let fields = h.state().dialogs.open().unwrap().fields();
    assert_eq!(
        fields[0].value(),
        cv_model::dialog::Value::Text("QA Test Page".into())
    );
    assert_eq!(
        fields[2].value(),
        cv_model::dialog::Value::Text("guides/qa-test-page.md".into())
    );
}

#[test]
fn dialog_text_fields_are_editable_text_controls_to_accessibility() {
    let mut h = harness();
    let key = "dialog-field-parent-box";
    let tree = h.rt.accessibility_tree();
    let (_, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .expect("text input in accessibility tree");
    assert_eq!(node.role(), Role::TextInput);
    assert!(node.supports_action(Action::SetValue));
    assert!(node.supports_action(Action::SetTextSelection));

    assert!(h.rt.accessibility_action(
        key,
        Action::SetValue,
        Some(ActionData::Value("/tmp/from-uia".into())),
    ));
    h.settle();
    assert_eq!(
        h.state().dialogs.open().unwrap().fields()[0].value(),
        cv_model::dialog::Value::Path("/tmp/from-uia".into())
    );
}
