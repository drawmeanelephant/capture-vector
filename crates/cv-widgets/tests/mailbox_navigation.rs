use cv_model::{module::Registry, workbench::Workbench};
use cv_widgets::harness::Harness;
use rune::accesskit::{Action, Role};

fn module(id: &str) -> Harness {
    let mut wb = Workbench::new(Registry::with_all());
    let index = wb.registry.index_of(id).unwrap();
    wb.activate(index);
    Harness::new(wb)
}

#[test]
fn inactive_mailbox_options_can_be_selected_through_accessibility() {
    for (id, initial, target) in [
        ("publish", "runs", "targets"),
        ("migrate", "runs", "new"),
        ("doctor", "engine", "watch"),
    ] {
        let mut h = module(id);
        assert_eq!(h.state().active_nav(), Some(initial), "{id}");
        let initial_key = format!("nav-{initial}");
        let target_key = format!("nav-{target}");
        let tree = h.rt.accessibility_tree();
        let (target_id, target_node) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(target_key.as_str()))
            .unwrap();
        assert_eq!(target_node.role(), Role::ListBoxOption, "{id}");
        assert_eq!(target_node.is_selected(), Some(false), "{id}");
        assert!(target_node.supports_action(Action::Click), "{id}");
        assert!(!target_node.supports_action(Action::Focus), "{id}");
        let (_, container) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.children().contains(target_id))
            .unwrap();
        assert_eq!(container.role(), Role::ListBox, "{id}");

        assert!(h.rt.accessibility_action(&target_key, Action::Click, None));
        h.settle();
        assert_eq!(h.state().active_nav(), Some(target), "{id}");
        let updated = h.rt.accessibility_tree();
        for (key, selected) in [(&initial_key, false), (&target_key, true)] {
            let (_, node) = updated
                .nodes
                .iter()
                .find(|(_, node)| node.author_id() == Some(key.as_str()))
                .unwrap();
            assert_eq!(node.is_selected(), Some(selected), "{id}: {key}");
        }
    }
}

#[test]
fn tab_cycles_mailboxes_and_arrows_move_the_item_list_selection() {
    let mut h = module("demo");
    assert_eq!(h.state().active_nav(), Some("session"));
    h.key("tab");
    assert_eq!(h.state().active_nav(), Some("pages"));
    h.key("down");
    let first = h.state().selected_key().unwrap().to_owned();
    h.key("down");
    assert_ne!(h.state().selected_key(), Some(first.as_str()));
    assert!(h.state().selected_key().is_some());
    assert_eq!(h.state().active_nav(), Some("pages"));
    h.key("shift+tab");
    assert_eq!(h.state().active_nav(), Some("session"));
}
