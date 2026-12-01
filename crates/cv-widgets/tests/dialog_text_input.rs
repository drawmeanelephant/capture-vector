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
