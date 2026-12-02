use super::*;

#[test]
fn the_status_bar_and_window_title_follow_the_open_workspace() {
    // No workspace: no identity affordance, the bare app title.
    let bare = Harness::new(init());
    assert!(!bare.has("status-workspace"));
    assert_eq!(window_label(&bare).as_deref(), Some("Capture Vector"));
    drop(bare);

    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let fake = Fake::new("happy", None);
    let env = fake.env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let root = wb.session.workspace.clone().expect("workspace open");
    let name = root.file_name().unwrap().to_string_lossy().into_owned();
    let mut h = Harness::new(wb);
    let chip = status_node(&h, "status-workspace");
    assert_eq!(chip["role"], "button");
    assert_eq!(chip["label"], format!("Workspace {name}"));
    assert_eq!(
        chip["help"].as_str().unwrap(),
        format!("{} — click to copy", root.display())
    );
    assert!(h.texts().iter().any(|t| t == &name), "{:?}", h.texts());
    assert_eq!(
        window_label(&h).as_deref(),
        Some(format!("{name} — Capture Vector").as_str())
    );

    // A click puts the full path on the clipboard and says so.
    h.script(&["click:status-workspace"]);
    assert_eq!(h.state().chrome.status, "Workspace path copied");
    let copies: Vec<&str> = h
        .state()
        .requests
        .iter()
        .filter_map(|r| match r {
            ShellRequest::Copy(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(copies, [root.display().to_string().as_str()]);

    // Switching moves the identity to the new root; nothing of the old
    // one stays in the chip or the title.
    let other = workspace("happy");
    open(h.state_mut(), other.path(), &env);
    h.settle();
    let other_root = h.state().session.workspace.clone().expect("workspace open");
    let other_name = other_root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_ne!(other_name, name, "the switch needs a different name");
    let chip = status_node(&h, "status-workspace");
    assert_eq!(chip["label"], format!("Workspace {other_name}"));
    assert_eq!(
        chip["help"].as_str().unwrap(),
        format!("{} — click to copy", other_root.display())
    );
    assert_eq!(
        window_label(&h).as_deref(),
        Some(format!("{other_name} — Capture Vector").as_str())
    );
}

fn status_node(h: &Harness, key: &str) -> serde_json::Value {
    h.tree()["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["key"] == key)
        .cloned()
        .unwrap_or_else(|| panic!("no node keyed {key}"))
}

/// The primary window's title, as the accessibility tree reports it.
fn window_label(h: &Harness) -> Option<String> {
    let tree = h.rt.accessibility_tree();
    let root = tree.tree.as_ref().expect("a11y tree has a root").root;
    tree.nodes
        .iter()
        .find(|(id, _)| *id == root)
        .and_then(|(_, n)| n.label().map(str::to_string))
}
