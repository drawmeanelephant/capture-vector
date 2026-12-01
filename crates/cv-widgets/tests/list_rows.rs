use cv_model::{module::Registry, workbench::Workbench};
use cv_widgets::harness::Harness;

fn research_shell() -> Harness {
    let mut wb = Workbench::new(Registry::with_all());
    let index = wb.registry.index_of("research").unwrap();
    wb.activate(index);
    Harness::new(wb)
}

#[test]
fn captured_note_replaces_the_empty_row_key_before_pointer_selection() {
    let mut h = research_shell();
    assert!(h.has("row-research-empty"));

    h.state_mut().run_command("research.capture.idea");
    h.settle();
    h.key("text:QA capture note");
    h.key("enter");

    assert_eq!(h.state().row(0).key, "note-0001");
    assert!(
        h.has("row-note-0001"),
        "the mounted row must take the note's key before keyboard navigation"
    );
    assert!(
        !h.has("row-research-empty"),
        "the placeholder key must not survive its replacement"
    );

    assert!(h.click("row-note-0001"));
    assert_eq!(h.state().selected_key(), Some("note-0001"));
}
