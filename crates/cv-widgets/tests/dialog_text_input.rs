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
    let (x, y) = (rect[0] + 12.0, rect[1] + 2.0);
    h.rt.pointer_down(x, y);
    h.rt.pointer_up(x, y);
    h.settle();
    assert_eq!(h.state().dialogs.open().unwrap().focus, 2);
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
fn clicking_the_visible_edge_of_a_dialog_text_field_moves_typing_there() {
    let mut h = form_harness();
    assert!(h.click("dialog-field-title-box"));
    h.key("text:QA Test Page");

    let elements = h.rt.elements();
    let input_pos = elements
        .iter()
        .position(|e| e.key.as_deref() == Some("dialog-field-path-box"))
        .unwrap();
    let input = &elements[input_pos];
    let wrapper = input.parent.map(|p| &elements[p]).unwrap_or(input);
    let (x, y) = (
        wrapper.rect[0] + wrapper.rect[2] * 0.5,
        wrapper.rect[1] + 4.0,
    );
    assert_eq!(
        input.rect, wrapper.rect,
        "the editable control covers the whole visible field box"
    );
    let hit =
        h.rt.element_at_with(x, y, rune::Pick::new().interactive(true))
            .expect("visible field edge hit");
    assert_eq!(hit.key(), Some("dialog-field-path-box"));
    h.rt.pointer_down(x, y);
    h.rt.pointer_up(x, y);
    h.settle();
    assert_eq!(h.state().dialogs.open().unwrap().focus, 2);
    h.key("text:guides/qa-test-page.md");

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
fn tabbing_to_another_dialog_text_field_moves_typing_there() {
    let mut h = form_harness();
    assert!(h.click("dialog-field-title-box"));
    h.key("text:QA Test Page");
    h.key("tab");
    h.key("tab");

    assert_eq!(h.state().dialogs.open().unwrap().focus, 2);
    h.key("text:guides/qa-test-page.md");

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
