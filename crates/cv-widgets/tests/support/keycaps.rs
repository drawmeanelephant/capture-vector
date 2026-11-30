use cv_model::module::Registry;
use cv_model::theme::Theme;
use cv_model::windows::WindowId;
use cv_model::workbench::Workbench;
use cv_ui_editor::EditorSession;
use cv_widgets::editor::{self, EditorWindow};
use rune::{Cx, El, Env, Runtime};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;

fn render<S: 'static>(state: S, view: fn(&S, &mut Cx<S>) -> El, size: (f32, f32)) -> Value {
    if let Some(platform) = super::PLATFORM {
        cv_widgets::keys::pin_keycaps(platform);
    }
    // Use the real views directly: the golden harnesses pin macOS.
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::with_text(state, view, size, env, cv_widgets::fonts::text_system());
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
    cv_widgets::tree::element_tree(&rt)
}

fn node<'a>(tree: &'a Value, key: &str) -> &'a Value {
    tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["key"] == key)
        .unwrap_or_else(|| panic!("no element {key}"))
}

fn texts<'a>(tree: &'a Value, key: &str) -> Vec<&'a str> {
    let path = format!("{}/", node(tree, key)["path"].as_str().unwrap());
    tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["path"].as_str().is_some_and(|p| p.starts_with(&path)))
        .filter_map(|n| n["text"].as_str())
        .collect()
}

fn workbench() -> Workbench {
    let mut wb = Workbench::new(Registry::with_all());
    wb.set_reduced_motion(true);
    wb
}

#[test]
fn editor_command_tooltips_follow_the_platform() {
    let ses = Rc::new(RefCell::new(EditorSession::new()));
    let buf = ses.borrow_mut().open("p.md", "one\n", None);
    let tree = render(
        EditorWindow::new(WindowId(1), ses, buf, Theme::dark()),
        editor::view,
        editor::SIZE,
    );
    let expected = if super::MAC {
        ["Undo  ⌘Z", "Redo  ⇧⌘Z", "Save  ⌘S"]
    } else {
        ["Undo  Ctrl+Z", "Redo  Ctrl+Shift+Z", "Save  Ctrl+S"]
    };
    for (key, help) in ["editor-undo", "editor-redo", "editor-save"]
        .into_iter()
        .zip(expected)
    {
        assert_eq!(node(&tree, key)["help"], help, "{key}");
    }
}

#[test]
fn palette_rows_draw_platform_keycaps() {
    let mut wb = workbench();
    wb.palette.open = true;
    wb.palette.query = "command palette".into();
    let tree = render(wb, cv_widgets::shell::view, cv_widgets::app::SIZE);
    let modifier = if super::MAC { "⌘" } else { "Ctrl" };
    assert_eq!(
        texts(&tree, "cmd-shell.palette"),
        ["Command palette", modifier, "K"]
    );

    let mut wb = workbench();
    wb.palette.open = true;
    wb.palette.query = "open workspace".into();
    let tree = render(wb, cv_widgets::shell::view, cv_widgets::app::SIZE);
    let caps = if super::MAC {
        ["⇧", "⌘", "O"]
    } else {
        ["Ctrl", "Shift", "O"]
    };
    let shown = texts(&tree, "cmd-shell.workspace.open");
    assert_eq!(shown, [vec!["Open workspace…"], caps.to_vec()].concat());
}

#[test]
fn command_buttons_draw_platform_keycaps_and_tooltips() {
    let tree = render(workbench(), cv_widgets::shell::view, cv_widgets::app::SIZE);
    let (modifiers, chord) = if super::MAC {
        (["⇧", "⌘"], "⇧⌘")
    } else {
        (["Ctrl", "Shift"], "Ctrl+Shift+")
    };
    for (key, label, letter) in [
        ("list-empty-open", "Open workspace…", "O"),
        ("list-empty-new", "New workspace…", "N"),
    ] {
        assert_eq!(
            texts(&tree, key),
            [label, modifiers[0], modifiers[1], letter],
            "{key}"
        );
        assert_eq!(
            node(&tree, key)["help"],
            format!("{label}  {chord}{letter}")
        );
    }
}
