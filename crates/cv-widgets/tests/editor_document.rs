//! Long-document editor behavior: bounded scrolling, advisory-sketch
//! coalescing, compact frontmatter, and problem navigation.

use cv_core::diagnostic::{Diagnostic, Severity, Span, StderrDiagnostic};
use cv_core::engine::{Engine, Verb};
use cv_core::events::BuildId;
use cv_fixtures::stub_engine::StubEngine;
use cv_model::theme::Theme;
use cv_model::windows::WindowId;
use cv_ui_editor::{BufferId, EditorSession};
use cv_widgets::editor::{self, EditorWindow};
use rune::accesskit::Role;
use rune::{Key, KeyEvent, Mods, Runtime};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn session() -> Rc<RefCell<EditorSession>> {
    Rc::new(RefCell::new(EditorSession::new()))
}

fn window(ses: &Rc<RefCell<EditorSession>>, id: u32, buf: BufferId) -> Runtime<EditorWindow> {
    editor::runtime(EditorWindow::new(
        WindowId(id),
        ses.clone(),
        buf,
        Theme::dark(),
    ))
}

fn settle(rt: &mut Runtime<EditorWindow>) {
    for _ in 0..40 {
        rt.frame(1.0 / 30.0);
    }
}

fn click(rt: &mut Runtime<EditorWindow>, key: &str) {
    settle(rt);
    click_now(rt, key);
}

fn click_now(rt: &mut Runtime<EditorWindow>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn key(rt: &mut Runtime<EditorWindow>, token: &str) {
    rt.key(cv_widgets::keys::parse(token).remove(0));
    settle(rt);
}

fn focused_key(rt: &Runtime<EditorWindow>) -> Option<String> {
    rt.elements()
        .iter()
        .find(|e| e.focused)
        .and_then(|e| e.key.clone())
}

fn type_str(rt: &mut Runtime<EditorWindow>, s: &str) {
    rt.paste(s);
    settle(rt);
}

fn stub_build(corpus: &str) -> (BuildId, Vec<Diagnostic>) {
    let engine = StubEngine::new(corpus);
    let seen = Arc::new(Mutex::new(None));
    let s = seen.clone();
    engine
        .run(
            &Verb::Build,
            Box::new(move |env| *s.lock().unwrap() = env.build_id),
        )
        .expect("stub run");
    let build = seen
        .lock()
        .unwrap()
        .clone()
        .expect("envelope carries a build id");
    let stderr = cv_fixtures::corpus(corpus).file_str("build/stderr.txt");
    let diags = stderr
        .lines()
        .filter_map(StderrDiagnostic::parse)
        .map(|d| Diagnostic {
            build_version: Some(build.clone()),
            ..Diagnostic::from(&d)
        })
        .collect();
    (build, diags)
}

fn broken_page() -> String {
    std::fs::read_to_string(repo().join("fixtures/corpus-src/broken-wikilink/page.md")).unwrap()
}

fn element(rt: &Runtime<EditorWindow>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} not mounted"))
}

fn rect(rt: &Runtime<EditorWindow>, key: &str) -> [f32; 4] {
    element(rt, key).rect
}

fn scoped_texts(rt: &Runtime<EditorWindow>, key: &str) -> Vec<String> {
    let els = rt.elements();
    let root = els
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} not mounted"));
    let prefix = format!("{}/", root.path);
    els.into_iter()
        .filter(|e| e.path.starts_with(&prefix))
        .filter_map(|e| e.text)
        .collect()
}

/// A long real page: the broken-wikilink fixture plus hard-wrapped body
/// lines, so the same document exercises overflow and gutter alignment.
fn long_page(lines: usize) -> String {
    let mut page = broken_page();
    for n in 0..lines {
        page.push_str(&format!(
            "Padding line {n:04}: hard wrapped prose keeps the editor body measurable.\n"
        ));
        if n % 8 == 7 {
            page.push('\n');
        }
    }
    page
}

#[test]
fn long_document_body_scrolls_inside_a_bounded_viewport_and_edits_at_end() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &long_page(420), None);
    let (build, diags) = stub_build("broken-wikilink");
    ses.borrow_mut().ingest_build(build, &diags);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);

    let viewport = element(&rt, "editor-body-scroll");
    assert_eq!(
        viewport.scroll_axes,
        [false, true],
        "the body viewport scrolls vertically: {viewport:?}"
    );
    assert!(viewport.clips, "the body viewport clips overflow");
    assert!(
        viewport.rect[3] < editor::SIZE.1,
        "the viewport is bounded by the window, not the document: {:?}",
        viewport.rect
    );
    let body_start = element(&rt, "editor-body");
    assert!(
        body_start.rect[3] > viewport.rect[3] * 2.0,
        "the long input overflows its viewport: body {:?}, viewport {:?}",
        body_start.rect,
        viewport.rect
    );

    let before_body_y = body_start.rect[1];
    let before_gutter_y = rect(&rt, "gutter-6")[1];
    let shown = viewport.visible;
    rt.wheel(shown[0] + shown[2] * 0.5, shown[1] + shown[3] * 0.5, -500.0);
    settle(&mut rt);
    let after_body_y = rect(&rt, "editor-body")[1];
    let after_gutter_y = rect(&rt, "gutter-6")[1];
    assert!(
        after_body_y < before_body_y - 100.0,
        "the wheel scrolls the long body: before {before_body_y}, after {after_body_y}"
    );
    assert!(
        ((after_gutter_y - before_gutter_y) - (after_body_y - before_body_y)).abs() < 0.6,
        "gutter and body move together: gutter {before_gutter_y}→{after_gutter_y}, body {before_body_y}→{after_body_y}"
    );

    let shown_body = element(&rt, "editor-body").visible;
    rt.pointer_down(
        shown_body[0] + shown_body[2] * 0.5,
        shown_body[1] + shown_body[3] * 0.5,
    );
    rt.pointer_up(
        shown_body[0] + shown_body[2] * 0.5,
        shown_body[1] + shown_body[3] * 0.5,
    );
    settle(&mut rt);

    // Ctrl+End is document-end on every target; Cmd as well keeps the chord
    // inside the platform's document-navigation spelling.
    rt.key(KeyEvent {
        key: Key::End,
        mods: Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    });
    settle(&mut rt);
    let viewport = element(&rt, "editor-body-scroll");
    let caret = element(&rt, "editor-body")
        .caret
        .expect("the focused body exposes its caret");
    assert_eq!(rt.state.body.range().1, rt.state.body.text.len());
    assert!(
        caret[1] >= viewport.rect[1]
            && caret[1] + caret[3] <= viewport.rect[1] + viewport.rect[3] + 0.5,
        "the end caret is revealed inside the viewport: caret {caret:?}, viewport {:?}",
        viewport.rect
    );

    type_str(&mut rt, "end-edit");
    assert!(rt.state.body.text.ends_with("end-edit"));
    assert!(
        ses.borrow()
            .get(buf)
            .unwrap()
            .buffer
            .text()
            .ends_with("end-edit")
    );
}

#[test]
fn sustained_typing_coalesces_advisory_sketch_renders_until_the_debounce_fires() {
    let ses = session();
    let buf = ses.borrow_mut().open("long.md", &long_page(160), None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    let shown_body = element(&rt, "editor-body").visible;
    rt.pointer_down(
        shown_body[0] + shown_body[2] * 0.5,
        shown_body[1] + shown_body[3] * 0.5,
    );
    rt.pointer_up(
        shown_body[0] + shown_body[2] * 0.5,
        shown_body[1] + shown_body[3] * 0.5,
    );
    rt.key(KeyEvent {
        key: Key::End,
        mods: Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    });
    settle(&mut rt);
    assert_eq!(rt.state.body.range().1, rt.state.body.text.len());
    rune_kit::markdown::reset_block_builds();

    // Type for longer than the first keystroke's original 350 ms deadline.
    // A timer that is merely armed once rather than reset by sustained input
    // fires during this loop and fails the zero-build assertion below.
    for _ in 0..28 {
        rt.key(KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    let typed = "x".repeat(28);
    assert_eq!(rt.state.body.range().1, rt.state.body.text.len());
    assert!(
        rt.state.body.text.ends_with(&typed),
        "the scripted keystrokes reached the body"
    );
    assert_eq!(
        rune_kit::markdown::block_builds(),
        0,
        "sustained typing must not rebuild the full advisory sketch per keystroke"
    );
    assert!(
        !scoped_texts(&rt, "draft-sketch")
            .iter()
            .any(|t| t.contains(&typed)),
        "the advisory sketch may lag while typing continues"
    );

    rt.frame(0.5);
    rt.frame(1.0 / 60.0);
    assert!(
        rune_kit::markdown::block_builds() > 0,
        "the debounced refresh eventually renders the changed sketch"
    );
    assert!(
        scoped_texts(&rt, "draft-sketch")
            .iter()
            .any(|t| t.contains(&typed)),
        "the advisory sketch visibly refreshes after typing stops"
    );
}

#[test]
fn changing_the_editor_theme_rebuilds_the_memoized_sketch_in_that_theme() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    let before = element(&rt, "b0").text_color.expect("sketch text color");

    rt.state.theme = Theme::light();
    rt.invalidate();
    rt.frame(0.0);
    settle(&mut rt);

    let after = element(&rt, "b0").text_color.expect("sketch text color");
    assert_ne!(
        before, after,
        "the memoized Markdown must not retain dark-theme paint in a light-theme editor"
    );
}

#[test]
fn frontmatter_typing_also_coalesces_the_advisory_sketch_refresh() {
    let ses = session();
    let buf = ses.borrow_mut().open("long.md", &long_page(80), None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    let initial = rt.state.sketch.revision;
    click(&mut rt, "fm-status");

    for _ in 0..6 {
        rt.key(KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.sketch.revision, initial,
        "frontmatter keystrokes must not synchronously refresh the sketch"
    );

    rt.frame(0.5);
    rt.frame(1.0 / 60.0);
    let buffer_revision = ses.borrow().get(buf).unwrap().buffer.revision();
    assert_eq!(rt.state.sketch.revision, buffer_revision);
}

#[test]
fn a_second_window_over_the_same_buffer_shares_the_sketch_debounce_policy() {
    let ses = session();
    let buf = ses.borrow_mut().open("long.md", &long_page(80), None);
    let mut active = window(&ses, 1, buf);
    let mut passive = window(&ses, 2, buf);
    settle(&mut active);
    settle(&mut passive);
    let initial = passive.state.sketch.revision;
    click(&mut active, "editor-body");

    for _ in 0..6 {
        active.key(KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        });
        active.frame(1.0 / 60.0);
        passive.frame(1.0 / 60.0);
    }
    assert_eq!(active.state.sketch.revision, initial);
    assert_eq!(
        passive.state.sketch.revision, initial,
        "a passive window must not refresh the full sketch per sibling keystroke"
    );

    active.frame(0.5);
    passive.frame(0.5);
    active.frame(1.0 / 60.0);
    passive.frame(1.0 / 60.0);
    let buffer_revision = ses.borrow().get(buf).unwrap().buffer.revision();
    assert_eq!(active.state.sketch.revision, buffer_revision);
    assert_eq!(passive.state.sketch.revision, buffer_revision);
}

#[test]
fn a_revision_landing_before_an_old_sketch_wake_restarts_the_debounce() {
    let ses = session();
    let buf = ses.borrow_mut().open("long.md", &long_page(80), None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    let initial = rt.state.sketch.revision;

    let len = ses.borrow().get(buf).unwrap().buffer.text().len();
    ses.borrow_mut()
        .get_mut(buf)
        .unwrap()
        .buffer
        .insert(len, "a")
        .unwrap();
    rt.frame(0.01);
    assert_eq!(rt.state.sketch.revision, initial);

    let len = ses.borrow().get(buf).unwrap().buffer.text().len();
    ses.borrow_mut()
        .get_mut(buf)
        .unwrap()
        .buffer
        .insert(len, "b")
        .unwrap();
    rt.frame(0.4);
    assert_eq!(
        rt.state.sketch.revision, initial,
        "the newer revision must rearm the timer before the old wake is handled"
    );

    rt.frame(0.4);
    rt.frame(1.0 / 60.0);
    let buffer_revision = ses.borrow().get(buf).unwrap().buffer.revision();
    assert_eq!(rt.state.sketch.revision, buffer_revision);
}

#[test]
fn collapsing_frontmatter_recovers_body_space_and_preserves_edits_and_field_names() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    let summary = cv_ui_editor::frontmatter::SCHEMA
        .iter()
        .position(|k| k.key == "summary")
        .unwrap();
    click(&mut rt, "fm-summary");
    type_str(&mut rt, "Recovered summary");

    let open_form_h = rect(&rt, "editor-form")[3];
    let open_body_top = rect(&rt, "editor-body")[1];
    click(&mut rt, "editor-form-toggle");

    assert!(
        rt.find("fm-summary").is_none(),
        "collapsed frontmatter unmounts its inputs"
    );
    let collapsed_form_h = rect(&rt, "editor-form")[3];
    let viewport = rect(&rt, "editor-body-scroll");
    assert!(
        collapsed_form_h < open_form_h * 0.4,
        "the collapsed form is compact: open {open_form_h}, collapsed {collapsed_form_h}"
    );
    assert!(
        viewport[1] < open_body_top - 100.0,
        "the body moves up into the recovered space: open top {open_body_top}, viewport {viewport:?}"
    );
    assert!(
        rt.find("editor-dirty").is_some(),
        "edits stay honestly dirty"
    );
    assert_eq!(rt.state.fields[summary].text, "Recovered summary");
    assert!(
        ses.borrow()
            .get(buf)
            .unwrap()
            .buffer
            .text()
            .contains("summary: Recovered summary"),
        "collapsing is visual only; the buffer keeps the edit"
    );

    let toggle = element(&rt, "editor-form-toggle");
    assert_eq!(toggle.expanded, Some(false));
    let tree = rt.accessibility_tree();
    let (_, node) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("editor-form-toggle"))
        .expect("frontmatter toggle in the accessibility tree");
    assert_eq!(node.role(), Role::Button);
    assert!(
        node.label().is_some_and(|l| l.contains("Frontmatter")),
        "toggle label: {:?}",
        node.label()
    );
    let description = node.description().unwrap_or_default();
    for spec in cv_ui_editor::frontmatter::SCHEMA {
        assert!(
            description.contains(spec.key),
            "collapsed disclosure keeps field `{}` accessible in {description:?}",
            spec.key
        );
    }

    key(&mut rt, "space");
    assert!(rt.find("fm-summary").is_some());
    assert_eq!(rt.state.fields[summary].text, "Recovered summary");
}

#[test]
fn expanded_frontmatter_compacts_instead_of_starving_the_body_in_a_short_window() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    let open_fields_h = rect(&rt, "editor-form-fields")[3];

    for height in [320.0, 420.0] {
        rt.set_viewport((500.0, height), 1.0);
        settle(&mut rt);
        let viewport = rect(&rt, "editor-body-scroll");
        let main = rect(&rt, "editor-main");
        assert!(
            viewport[3] >= 150.0,
            "the body keeps a usable viewport at height {height}: {viewport:?}"
        );
        assert!(
            viewport[1] >= main[1] - 0.5 && viewport[1] + viewport[3] <= main[1] + main[3] + 0.5,
            "the body viewport stays inside the main pane at height {height}: viewport {viewport:?}, main {main:?}"
        );
        if height < 400.0 {
            assert!(
                rt.find("fm-summary").is_none(),
                "invisibly small frontmatter fields are compacted away at height {height}"
            );
        }
    }

    let viewport = element(&rt, "editor-body-scroll");
    assert_eq!(viewport.scroll_axes, [false, true]);
    assert!(viewport.clips);
    let fields = element(&rt, "editor-form-fields");
    assert!(
        fields.rect[3] < open_fields_h,
        "the expanded form compacts instead of taking the body: open {open_fields_h}, short {:?}",
        fields.rect
    );
    assert_eq!(fields.scroll_axes, [false, true]);
    assert!(fields.clips);

    rt.update(|_, tx| tx.focus("fm-summary", false));
    settle(&mut rt);
    assert_eq!(focused_key(&rt).as_deref(), Some("fm-summary"));
    let input = element(&rt, "fm-summary");
    assert!(
        input.visible[3] >= input.rect[3] - 0.5,
        "focusing a compacted field reveals it instead of leaving it clipped: {:?} visible {:?}",
        input.rect,
        input.visible
    );
}

#[test]
fn problem_jump_focuses_the_body_and_reveals_an_offscreen_target() {
    check_problem_jump(settle);
}

#[test]
fn problem_jump_stays_visible_when_clicked_on_the_first_frame() {
    check_problem_jump(|rt| {
        rt.frame(1.0 / 30.0);
    });
}

fn check_problem_jump(prepare: impl FnOnce(&mut Runtime<EditorWindow>)) {
    let page = long_page(180);
    let needle = "Padding line 0100";
    let start = page.find(needle).unwrap();
    let end = start + needle.len();
    let line = page[..start].bytes().filter(|b| *b == b'\n').count() + 1;
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &page, None);
    let (build, _) = stub_build("happy");
    let diags = vec![Diagnostic {
        code: "EREFERENCEMISSING".to_string(),
        severity: Severity::Error,
        span: Some(Span {
            path: "page.md".to_string(),
            start: start as u32,
            end: end as u32,
            line: line as u32,
            col: 1,
        }),
        message: "late target".to_string(),
        build_version: Some(build.clone()),
    }];
    ses.borrow_mut().ingest_build(build, &diags);
    let mut rt = window(&ses, 1, buf);
    prepare(&mut rt);
    let before_body_y = rect(&rt, "editor-body")[1];

    click_now(&mut rt, "problem-0");

    assert_eq!(focused_key(&rt).as_deref(), Some("editor-body"));
    let (a, b) = rt.state.body.range();
    assert_eq!(&rt.state.body.text[a.min(b)..a.max(b)], needle);
    let after_body_y = rect(&rt, "editor-body")[1];
    assert!(
        after_body_y < before_body_y - 500.0,
        "the jump scrolls the offscreen target into view: body {before_body_y}→{after_body_y}"
    );
    let viewport = rect(&rt, "editor-body-scroll");
    let caret = element(&rt, "editor-body")
        .caret
        .expect("the focused body exposes its caret");
    assert!(
        caret[1] >= viewport[1] && caret[1] + caret[3] <= viewport[1] + viewport[3] + 0.5,
        "caret {caret:?}, viewport {viewport:?}"
    );
}
