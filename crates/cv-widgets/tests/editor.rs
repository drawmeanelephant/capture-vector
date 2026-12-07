//! L7 editor surface, driven headless: typing, form, problems, completion,
//! N buffers/windows, save, IME, degraded states.

use cv_core::diagnostic::{Diagnostic, StderrDiagnostic};
use cv_core::engine::{Engine, Verb};
use cv_core::events::BuildId;
use cv_fixtures::stub_engine::StubEngine;
use cv_model::theme::Theme;
use cv_model::windows::{CloseOutcome, WindowId, Windows};
use cv_ui_editor::completion::CompletionIndex;
use cv_ui_editor::problems::Freshness;
use cv_ui_editor::save::{FsWriter, SaveStatus};
use cv_ui_editor::{BufferId, EditorSession};
use cv_widgets::editor::{self, EditorWindow};
use rune::accesskit::{Action, Role};
use rune::{Ime, Key, KeyEvent, Mods, Runtime};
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

/// Run frames until enter/exit transitions land (a fresh element is
/// unpickable at opacity 0).
fn settle(rt: &mut Runtime<EditorWindow>) {
    for _ in 0..40 {
        rt.frame(1.0 / 30.0);
    }
}

fn click(rt: &mut Runtime<EditorWindow>, key: &str) {
    settle(rt);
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

fn focus_control(rt: &mut Runtime<EditorWindow>, key_name: &str) {
    for _ in 0..16 {
        if focused_key(rt).as_deref() == Some(key_name) {
            return;
        }
        key(rt, "tab");
    }
    panic!(
        "Tab traversal never reached {key_name}; focus is {:?}",
        focused_key(rt)
    );
}

fn texts(rt: &Runtime<EditorWindow>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

/// Focus the body and put the caret at body byte `at`.
fn caret(rt: &mut Runtime<EditorWindow>, at: usize) {
    click(rt, "editor-body");
    rt.state.body.set_caret(at);
}

fn type_str(rt: &mut Runtime<EditorWindow>, s: &str) {
    rt.paste(s);
    settle(rt);
}

/// Diagnostics of one StubEngine verb run: the build id comes from the
/// emitted envelope, the diagnostics from the corpus's captured stderr.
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

    for _ in 0..8 {
        rt.key(KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.body.range().1, rt.state.body.text.len());
    assert!(
        rt.state.body.text.ends_with("xxxxxxxx"),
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
            .any(|t| t.contains("xxxxxxxx")),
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
            .any(|t| t.contains("xxxxxxxx")),
        "the advisory sketch visibly refreshes after typing stops"
    );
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
fn broken_wikilink_reports_line_goes_stale_on_typing_and_clears() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window(&ses, 1, buf);

    let (build, diags) = stub_build("broken-wikilink");
    ses.borrow_mut().ingest_build(build, &diags);
    rt.frame(0.0);
    let rail = rt.state.problems();
    assert_eq!(rail.len(), 1);
    assert_eq!(rail[0].diagnostic.code, "EREFERENCEMISSING");
    assert_eq!(rail[0].line, Some(5), "page.md:6 is 0-based line 5");
    assert_eq!(rail[0].freshness, Freshness::Fresh);
    assert!(rt.find("gutter-6").is_some());
    let shown = texts(&rt);
    assert!(shown.iter().any(|t| t == "EREFERENCEMISSING"), "code chip");
    assert!(shown.iter().any(|t| t == "page.md:6:20"), "location");

    // Click-to-span: the caret lands on line 6 of the file.
    click(&mut rt, "problem-0");
    let off = rt.state.body.range().0;
    let line6 = rt.state.body.text[off..]
        .lines()
        .next()
        .unwrap()
        .to_string();
    assert!(line6.starts_with("This page links to"), "{line6:?}");

    // Typing makes the old build's diagnostic stale: dimmed, never remapped.
    let target = "non-existent-page-target";
    let fix_at = rt.state.body.text.find(target).unwrap();
    click(&mut rt, "editor-body");
    rt.state.body.anchor = fix_at;
    rt.state.body.focus = fix_at + target.len();
    type_str(&mut rt, "broken-link-page");
    assert!(rt.state.body.text.contains("[[broken-link-page]]"));
    assert!(rt.state.is_dirty());
    let rail = rt.state.problems();
    assert_eq!(rail[0].freshness, Freshness::Stale);
    assert_eq!(rail[0].target, None, "stale spans are not remapped");
    assert!(rt.find("problems-stale").is_some());
    assert!(
        texts(&rt)
            .iter()
            .any(|t| t.contains("[[broken-link-page]]")),
        "sketch follows the buffer"
    );

    // The next (clean) build clears the rail.
    let (clean, none) = stub_build("happy");
    assert!(none.is_empty());
    ses.borrow_mut().ingest_build(clean, &none);
    rt.frame(0.0);
    assert!(rt.state.problems().is_empty());
    assert!(rt.find("problems-empty").is_some());
    assert!(rt.find("gutter-6").is_none());
}

#[test]
fn editor_form_geometry_uses_roomier_tokens_and_flexible_hints() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    let t = rt.state.theme.clone();
    let rect = |key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} not mounted"))
            .rect
    };
    assert_eq!(rect("editor-side")[2], t.spacing.editor_side_w);
    assert_eq!(rect("fm-box-title")[3], t.spacing.editor_field_h);
    assert_eq!(rect("editor-gutter")[2], t.spacing.editor_gutter_w);
    assert!(
        rect("editor-body")[3] >= t.spacing.editor_body_min_h,
        "body keeps its minimum height: {:?}",
        rect("editor-body")
    );
    assert!(
        rect("fm-box-title")[2] > 300.0,
        "the field takes the space a fixed hint used to reserve: {:?}",
        rect("fm-box-title")
    );
    let hint = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some("one line"))
        .expect("short field hint");
    assert!(
        hint.rect[2] < 100.0,
        "short hints shrink instead of reserving the maximum: {:?}",
        hint.rect
    );
    let long_hint = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some("YYYY-MM-DDTHH:MM:SSZ (needs summary)"))
        .expect("long field hint");
    assert!(
        long_hint.rect[2] <= t.spacing.editor_hint_w + 0.5,
        "long hints remain capped: {:?}",
        long_hint.rect
    );
}

#[test]
fn form_edits_frontmatter_and_undo_restores_it() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window(&ses, 1, buf);
    let title = cv_ui_editor::frontmatter::SCHEMA
        .iter()
        .position(|k| k.key == "title")
        .unwrap();
    assert_eq!(rt.state.fields[title].text, "Page with Broken Wikilink");

    click(&mut rt, "fm-status");
    type_str(&mut rt, "draft");
    let text = ses.borrow().get(buf).unwrap().buffer.text();
    assert!(
        text.starts_with(
            "---\nid: broken-link-page\ntitle: Page with Broken Wikilink\nstatus: draft\n---\n"
        ),
        "{text}"
    );
    assert!(
        rt.state.body.text.starts_with("\nThis page links to"),
        "body editor shows only the body"
    );

    rt.state.undo();
    rt.frame(0.0);
    assert_eq!(ses.borrow().get(buf).unwrap().buffer.text(), broken_page());
    assert!(!rt.state.is_dirty());
    rt.state.redo();
    assert!(
        ses.borrow()
            .get(buf)
            .unwrap()
            .buffer
            .text()
            .contains("status: draft")
    );
}

#[test]
fn wikilink_completion_comes_from_captured_completion_json() {
    let json =
        std::fs::read_to_string(repo().join("fixtures/editor/captures/parity/completion.json"))
            .unwrap();
    let ses = session();
    ses.borrow_mut().completion = Some(CompletionIndex::parse(&json).unwrap());
    let buf = ses
        .borrow_mut()
        .open("content/new.md", "---\ntitle: New\n---\nSee ", None);
    let mut rt = window(&ses, 1, buf);
    let end = rt.state.body.text.len();
    caret(&mut rt, end);
    type_str(&mut rt, "[[gu");
    assert!(rt.find("completion").is_some());
    assert!(texts(&rt).iter().any(|t| t == "guide"));
    click(&mut rt, "complete-0");
    assert_eq!(rt.state.body.text, "See [[guide]]");
    assert!(rt.find("completion").is_none());
    assert!(
        ses.borrow()
            .get(buf)
            .unwrap()
            .buffer
            .text()
            .ends_with("See [[guide]]")
    );
}

#[test]
fn n_buffers_in_n_windows_keep_their_own_state_and_dirty_close_confirms() {
    let ses = session();
    let a = ses.borrow_mut().open("a.md", "alpha\n", None);
    let b = ses.borrow_mut().open("b.md", "beta\n", None);
    let mut wins = Windows::new();
    let wa = wins.open_companion(editor::MODULE, "a.md", "a");
    let wb = wins.open_companion(editor::MODULE, "b.md", "b");
    let mut ra = window(&ses, wa.0, a);
    let mut rb = window(&ses, wb.0, b);
    editor::host::bind(wa, a);
    editor::host::bind(wb, b);

    caret(&mut ra, 5);
    type_str(&mut ra, "!");
    caret(&mut rb, 0);
    assert_eq!(ra.state.body.text, "alpha!\n");
    assert_eq!(rb.state.body.text, "beta\n");
    assert_eq!(ra.state.body.range(), (6, 6));
    assert_eq!(rb.state.body.range(), (0, 0));

    editor::host::sync_dirty_from(&mut wins, &ses.borrow());
    assert_eq!(wins.close(wb, false), CloseOutcome::Closed(vec![wb]));
    assert_eq!(wins.close(wa, false), CloseOutcome::NeedsConfirm(vec![wa]));
    assert!(
        !ses.borrow_mut().close(a, false),
        "dirty buffer survives an unforced close"
    );
    ra.state.undo();
    editor::host::sync_dirty_from(&mut wins, &ses.borrow());
    assert_eq!(wins.close(wa, false), CloseOutcome::Closed(vec![wa]));
}

#[test]
fn enter_on_the_focused_command_button_activates_it() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "x", None);
    let mut rt = window(&ses, 1, buf);
    caret(&mut rt, 1);
    type_str(&mut rt, "y");
    focus_control(&mut rt, "editor-save");
    key(&mut rt, "enter");
    assert!(
        matches!(rt.state.save_status(), SaveStatus::Failed { .. }),
        "{:?}",
        rt.state.save_status()
    );
}

#[test]
fn enter_on_the_focused_icon_command_activates_it() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "x", None);
    let mut rt = window(&ses, 1, buf);
    caret(&mut rt, 1);
    type_str(&mut rt, "y");
    focus_control(&mut rt, "editor-undo");
    key(&mut rt, "enter");
    assert_eq!(rt.state.body.text, "x");
}

#[test]
fn space_on_the_focused_icon_command_activates_it() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "x", None);
    let mut rt = window(&ses, 1, buf);
    caret(&mut rt, 1);
    type_str(&mut rt, "y");
    rt.state.undo();
    focus_control(&mut rt, "editor-redo");
    key(&mut rt, "space");
    assert_eq!(rt.state.body.text, "xy");
}

#[test]
fn save_stages_through_fs_writer_and_clears_dirty() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.md"), "one\n").unwrap();
    let ses = session();
    let base = cv_ui_editor::save::fingerprint_file(&dir.path().join("p.md")).unwrap();
    let buf = ses.borrow_mut().open("p.md", "one\n", base);
    let w = EditorWindow::new(WindowId(1), ses.clone(), buf, Theme::dark())
        .with_writer(Arc::new(FsWriter::new(dir.path())));
    let mut rt = editor::runtime(w);
    caret(&mut rt, 3);
    type_str(&mut rt, " two");
    assert!(rt.find("editor-dirty").is_some());
    rt.key(cv_widgets::keys::parse("mod+s").remove(0));
    rt.frame(0.0);
    rt.state.wait_save();
    rt.frame(0.0);
    assert!(
        matches!(rt.state.save_status(), SaveStatus::Saved { .. }),
        "{:?}",
        rt.state.save_status()
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("p.md")).unwrap(),
        "one two\n"
    );
    assert!(rt.find("editor-dirty").is_none());
    assert!(texts(&rt).iter().any(|t| t == "Saved"));
}

#[test]
fn save_without_writer_fails_honestly() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "x", None);
    let mut rt = window(&ses, 1, buf);
    caret(&mut rt, 1);
    type_str(&mut rt, "y");
    click(&mut rt, "editor-save");
    assert!(matches!(rt.state.save_status(), SaveStatus::Failed { .. }));
    assert!(rt.state.is_dirty());
    assert!(texts(&rt).iter().any(|t| t.starts_with("Not saved:")));
}

#[test]
fn ime_composition_commits_into_the_buffer() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "caf", None);
    let mut rt = window(&ses, 1, buf);
    caret(&mut rt, 3);
    rt.ime(Ime::Preedit("e".into(), Some((1, 1)), vec![]));
    rt.frame(0.0);
    assert_eq!(
        ses.borrow().get(buf).unwrap().buffer.text(),
        "caf",
        "preedit is not text yet"
    );
    rt.ime(Ime::Commit("é".into()));
    rt.frame(0.0);
    assert_eq!(ses.borrow().get(buf).unwrap().buffer.text(), "café");
    assert_eq!(ses.borrow().get(buf).unwrap().buffer.len_bytes(), 5);
}

#[test]
fn ime_area_follows_the_caret_and_spans_the_conversion_clause() {
    // The candidate window opens where `rt.ime_area` points (winit's
    // `firstRectForCharacterRange` serves it to the OS input method), so the
    // area is the app-side half of candidate-window placement: it must track
    // the caret, and during conversion it must span the converted clause as
    // it does in a native field. Caret moves go through real key input: direct
    // state mutation does not invalidate the paint walk that publishes the area.
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "caf\n", None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    assert!(
        rt.ime_area.is_none(),
        "no focused input publishes no IME area"
    );
    click(&mut rt, "editor-body");
    for _ in 0..5 {
        key(&mut rt, "left");
    }
    let line_start = rt.ime_area.expect("a focused input publishes an IME area");
    assert_eq!(
        rt.state.body.range(),
        (0, 0),
        "five lefts reach the document start"
    );
    for _ in 0..2 {
        key(&mut rt, "right");
    }
    let byte_two = rt.ime_area.expect("the IME area keeps tracking the caret");
    assert!(
        byte_two[0] > line_start[0],
        "the caret area moves right with the caret: {byte_two:?} vs {line_start:?}"
    );
    assert_eq!(
        byte_two[1], line_start[1],
        "both carets are on the same line, so the vertical band matches"
    );

    // A non-collapsed preedit cursor is what a conversion target clause looks
    // like: 今日は is 9 bytes, fully selected as the conversion target.
    rt.ime(Ime::Preedit(
        "\u{4eca}\u{65e5}\u{306f}".into(),
        Some((0, 9)),
        vec![],
    ));
    settle(&mut rt);
    let clause = rt.ime_area.expect("IME area during conversion");
    assert!(
        clause[2] > byte_two[2] + 10.0,
        "the conversion clause spans much wider than the caret stub: {clause:?} vs {byte_two:?}"
    );
    assert!(
        (clause[0] - byte_two[0]).abs() < 2.0,
        "the clause opens at the composition caret, not elsewhere: {clause:?} vs {byte_two:?}"
    );

    // A collapsed preedit cursor puts the area at the caret inside the
    // composition, right of the composed text.
    rt.ime(Ime::Preedit(
        "\u{304d}\u{3087}\u{3046}".into(),
        Some((9, 9)),
        vec![],
    ));
    settle(&mut rt);
    let collapsed = rt
        .ime_area
        .expect("IME area with a collapsed preedit cursor");
    assert!(
        collapsed[0] > byte_two[0] + 10.0,
        "the area follows the caret to the end of the preedit: {collapsed:?} vs {byte_two:?}"
    );

    rt.ime(Ime::Commit("\u{4eca}\u{65e5}".into()));
    settle(&mut rt);
    let after = rt.ime_area.expect("IME area after the commit");
    assert!(
        after[2] <= byte_two[2] + 2.0,
        "after the commit the area is a caret stub again: {after:?} vs {byte_two:?}"
    );
}

#[test]
fn degraded_inputs_are_disclosed_not_fatal() {
    let ses = session();
    // Unknown key + unparsed line + no completion index.
    let buf = ses
        .borrow_mut()
        .open("p.md", "---\nparentEntry: x\n  nested\n---\n[[gu", None);
    let mut rt = window(&ses, 1, buf);
    assert!(rt.find("fm-note-0").is_some() && rt.find("fm-note-1").is_some());
    let end = rt.state.body.text.len();
    caret(&mut rt, end);
    rt.frame(0.0);
    assert!(
        rt.find("completion").is_none(),
        "no completion.json: no guesses"
    );
    // Body-only file: the form still offers every closed-schema key.
    let plain = ses.borrow_mut().open("q.md", "just text", None);
    let rq = window(&ses, 2, plain);
    assert!(rq.find("fm-title").is_some() && rq.find("fm-yield").is_some());
    assert_eq!(rq.state.body.text, "just text");
    assert!(texts(&rq).iter().any(|t| t == cv_ui_editor::sketch::LABEL));
}

#[test]
fn editor_draft_markdown_keeps_inline_code_layout_bytes_out_of_accessibility_text() {
    let source = "The frontmatter `id` is derived.\n\n漢字`code`漢字";
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", source, None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    assert!(rt.find("draft-sketch").is_some());

    let els = rt.elements();
    let root = els
        .iter()
        .find(|e| e.key.as_deref() == Some("draft-sketch"))
        .expect("draft sketch element");
    let prefix = format!("{}/", root.path);
    let visual = els
        .iter()
        .filter(|e| e.path.starts_with(&prefix) && !e.exiting)
        .filter_map(|e| e.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    for ch in ['\u{202f}', '\u{2066}', '\u{2069}', '\u{200b}'] {
        assert!(
            visual.contains(ch),
            "test input must exercise visual U+{:04X}: {visual:?}",
            ch as u32
        );
    }

    let spoken = cv_widgets::harness::accessibility_text(&rt).join("\n");
    assert!(
        spoken.contains("The frontmatter id is derived."),
        "clean inline-code sentence is exposed: {spoken:?}"
    );
    assert!(
        spoken.contains("漢字code漢字"),
        "clean break-opportunity case is exposed: {spoken:?}"
    );
    for ch in ['\u{202f}', '\u{2066}', '\u{2069}', '\u{200b}'] {
        assert!(
            !spoken.contains(ch),
            "accessibility text exposes U+{:04X}: {spoken:?}",
            ch as u32
        );
    }
}

#[test]
fn editor_accessibility_tree_names_each_editable_field() {
    for decorations in [false, true] {
        let ses = session();
        let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
        let mut editor = EditorWindow::new(WindowId(1), ses, buf, Theme::dark());
        editor.decorations = decorations;
        let mut rt = editor::runtime(editor);
        settle(&mut rt);

        let tree = rt.accessibility_tree();
        let assert_field = |key: &str, name: &str, role: Role| {
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.author_id() == Some(key))
                .unwrap_or_else(|| panic!("{key} missing from the accessibility tree"));
            assert_eq!(node.role(), role, "{key}");
            assert_eq!(node.label(), Some(name), "{key}");
            assert!(
                node.supports_action(Action::Focus),
                "{key} cannot be focused"
            );
            assert!(
                node.supports_action(Action::ReplaceSelectedText),
                "{key} is not editable"
            );
        };

        for spec in cv_ui_editor::frontmatter::SCHEMA {
            assert_field(&format!("fm-{}", spec.key), spec.key, Role::TextInput);
        }
        assert_field("editor-body", "Markdown body", Role::MultilineTextInput);
    }
}

fn cjk_window() -> Runtime<EditorWindow> {
    const TEXT: &str = "日本語お\n中文漢字\n한국어\n";
    let ses = session();
    let buf = ses.borrow_mut().open("cjk.md", TEXT, None);
    if let Some(e) = ses.borrow_mut().get_mut(buf) {
        e.save = SaveStatus::Failed {
            message: "日本語お".into(),
        };
    }
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    rt
}

fn window_with_size(
    ses: &Rc<RefCell<EditorSession>>,
    id: u32,
    buf: BufferId,
    size: (f32, f32),
) -> Runtime<EditorWindow> {
    let w = EditorWindow::new(WindowId(id), ses.clone(), buf, Theme::dark());
    let env = rune::Env {
        system_dark: true,
        scale: 1.0,
    };
    cv_widgets::keys::pin_keycaps(rune::KeyPlatform::Mac);
    let mut rt = Runtime::with_text(w, editor::view, size, env, cv_widgets::fonts::text_system());
    rt.poll = Some(editor::poll);
    rt.on_key = Some(editor::on_key);
    rt.frame(0.0);
    rt
}

fn broken_golden_window(size: (f32, f32), collapsed: bool) -> Runtime<EditorWindow> {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window_with_size(&ses, 1, buf, size);
    let (build, diags) = stub_build("broken-wikilink");
    ses.borrow_mut().ingest_build(build, &diags);
    settle(&mut rt);
    if collapsed {
        click(&mut rt, "editor-form-toggle");
    }
    rt
}

#[test]
fn editor_goldens() {
    let rt = broken_golden_window(editor::SIZE, false);
    let collapsed = broken_golden_window(editor::SIZE, true);
    let collapsed_small = broken_golden_window((760.0, 520.0), true);
    let (_ses, _buf, close, _dir) = dirty_closed_window();
    let dir = repo().join("fixtures/ui/golden/editor");
    let mut errs = vec![];
    let cjk = cjk_window();
    for (scene, rt) in [
        ("broken-wikilink", &rt),
        ("broken-wikilink-collapsed", &collapsed),
        ("broken-wikilink-collapsed-small", &collapsed_small),
        ("close-prompt", &close),
        ("editor-cjk", &cjk),
    ] {
        let els = rt.elements();
        for (kind, v) in [
            ("tree", cv_widgets::tree::element_tree(rt)),
            ("layout", cv_widgets::tree::layout(&els)),
        ] {
            let name = format!("{scene}.{kind}");
            if let Err(e) = cv_widgets::harness::check_golden(&dir, &name, &v) {
                errs.push(e);
            }
        }
    }
    assert!(errs.is_empty(), "{}", errs.join("\n"));
}

#[test]
fn first_body_edit_after_a_fence_at_eof_keeps_the_frontmatter() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "---\ntitle: P\n---", None);
    let mut rt = window(&ses, 1, buf);
    click(&mut rt, "editor-body");
    type_str(&mut rt, "hi");
    assert_eq!(
        ses.borrow().get(buf).unwrap().buffer.text(),
        "---\ntitle: P\n---\nhi"
    );
    assert_eq!(rt.state.body.text, "hi");
}

#[test]
fn form_field_keeps_a_typed_space_between_words() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "---\ntitle: P\n---\n", None);
    let mut rt = window(&ses, 1, buf);
    click(&mut rt, "fm-summary");
    type_str(&mut rt, "two words");
    assert_eq!(
        ses.borrow().get(buf).unwrap().buffer.text(),
        "---\ntitle: P\nsummary: two words\n---\n"
    );
}

#[test]
fn engine_builds_reach_the_editor_session_through_the_tee() {
    use cv_core::events::engine::{BuildPhase, EngineEvent};
    use cv_core::events::{AppEvent, Cursor, Envelope, EventId, SessionId, SnapshotEpoch};
    use cv_core::id::WorkspaceId;
    let seen = Arc::new(Mutex::new(0));
    let s = seen.clone();
    let mut sink = editor::host::tee_builds(Box::new(move |_| *s.lock().unwrap() += 1));
    sink(Envelope {
        cause: None,
        workspace: WorkspaceId("w".into()),
        snapshot_epoch: SnapshotEpoch(0),
        build_id: Some(BuildId("tee-1".into())),
        cursor: Cursor {
            session: SessionId("s".into()),
            seq: 1,
        },
        event_id: EventId("e-1".into()),
        payload: AppEvent::Engine(EngineEvent::BuildFailed {
            phase: BuildPhase::Rebuild,
            diagnostics: vec![],
            recoverable: true,
        }),
    });
    assert_eq!(*seen.lock().unwrap(), 1, "the shell still gets every event");
    assert!(editor::host::ingest_builds());
    let ses = editor::host::session();
    assert_eq!(ses.borrow().current_build(), Some(&BuildId("tee-1".into())));
    assert!(!editor::host::ingest_builds());
}

#[test]
fn first_body_edit_closes_an_unclosed_frontmatter_block() {
    for (open, want) in [
        ("---", "---\n---\nhi"),
        ("---\ntitle: P\n", "---\ntitle: P\n---\nhi"),
    ] {
        let ses = session();
        let buf = ses.borrow_mut().open("p.md", open, None);
        let mut rt = window(&ses, 1, buf);
        click(&mut rt, "editor-body");
        type_str(&mut rt, "hi");
        assert_eq!(ses.borrow().get(buf).unwrap().buffer.text(), want);
        assert_eq!(rt.state.body.text, "hi");
    }
}

#[test]
fn return_in_the_body_breaks_the_line() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "one", None);
    let mut rt = window(&ses, 1, buf);
    caret(&mut rt, 3);
    rt.key(cv_widgets::keys::parse("enter").remove(0));
    settle(&mut rt);
    type_str(&mut rt, "two");
    assert_eq!(ses.borrow().get(buf).unwrap().buffer.text(), "one\ntwo");
}

fn dirty_closed_window() -> (
    Rc<RefCell<EditorSession>>,
    BufferId,
    Runtime<EditorWindow>,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.md"), "one\n").unwrap();
    let ses = session();
    let base = cv_ui_editor::save::fingerprint_file(&dir.path().join("p.md")).unwrap();
    let buf = ses.borrow_mut().open("p.md", "one\n", base);
    let w = EditorWindow::new(WindowId(7), ses.clone(), buf, Theme::dark())
        .with_writer(Arc::new(FsWriter::new(dir.path())));
    let mut rt = editor::runtime(w);
    caret(&mut rt, 3);
    type_str(&mut rt, " two");
    editor::host::on_closed(&mut rt.state);
    assert_eq!(editor::host::take_reopen(), vec![WindowId(7)]);
    assert!(editor::host::take_closed().is_empty());
    settle(&mut rt);
    assert!(rt.find("editor-close-prompt").is_some());
    (ses, buf, rt, dir)
}

#[test]
fn dirty_close_reopens_asking_and_discard_reverts_then_closes() {
    let (ses, buf, mut rt, dir) = dirty_closed_window();
    click(&mut rt, "editor-close-discard");
    assert_eq!(rt.shell_request, Some(rune::Shell::Close));
    assert!(!ses.borrow().is_dirty(buf));
    assert_eq!(ses.borrow().get(buf).unwrap().buffer.text(), "one\n");
    editor::host::on_closed(&mut rt.state);
    assert_eq!(editor::host::take_closed(), vec![WindowId(7)]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("p.md")).unwrap(),
        "one\n"
    );
}

#[test]
fn dirty_close_save_and_close_writes_then_closes() {
    let (ses, buf, mut rt, dir) = dirty_closed_window();
    click(&mut rt, "editor-close-save");
    rt.state.wait_save();
    rt.frame(0.0);
    assert_eq!(rt.shell_request, Some(rune::Shell::Close));
    assert!(!ses.borrow().is_dirty(buf));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("p.md")).unwrap(),
        "one two\n"
    );
}

#[test]
fn dirty_close_keep_editing_stays_open_and_dirty() {
    let (ses, buf, mut rt, _dir) = dirty_closed_window();
    click(&mut rt, "editor-close-cancel");
    assert_eq!(rt.shell_request, None);
    assert!(ses.borrow().is_dirty(buf));
    assert!(rt.find("editor-close-prompt").is_none());
}

#[test]
fn clean_close_is_reported_closed() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "one\n", None);
    let mut rt = window(&ses, 9, buf);
    editor::host::on_closed(&mut rt.state);
    assert!(editor::host::take_reopen().is_empty());
    assert_eq!(editor::host::take_closed(), vec![WindowId(9)]);
}

#[test]
fn return_follows_crlf_from_the_frontmatter() {
    let ses = session();
    let buf = ses
        .borrow_mut()
        .open("p.md", "---\r\ntitle: P\r\n---\r\n", None);
    let mut rt = window(&ses, 1, buf);
    click(&mut rt, "editor-body");
    rt.key(cv_widgets::keys::parse("enter").remove(0));
    settle(&mut rt);
    assert_eq!(
        ses.borrow().get(buf).unwrap().buffer.text(),
        "---\r\ntitle: P\r\n---\r\n\r\n"
    );
}

#[test]
fn window_over_a_buffer_that_is_not_open_shows_why_in_its_header() {
    let ses = session();
    let mut rt = window(&ses, 1, BufferId(42));
    settle(&mut rt);
    let err = editor::EditorError::BufferClosed(BufferId(42));
    assert_eq!(rt.state.error(), Some(err));
    assert!(rt.find("editor-error").is_some());
    assert!(texts(&rt).contains(&err.to_string()));
}

#[test]
fn window_over_an_open_buffer_shows_no_error() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "one\n", None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    assert_eq!(rt.state.error(), None);
    assert!(rt.find("editor-error").is_none());
}

fn a11y_disabled(rt: &Runtime<EditorWindow>, key: &str) -> bool {
    let tree = rt.accessibility_tree();
    let (_, node) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(key))
        .unwrap_or_else(|| panic!("{key} missing from the accessibility tree"));
    node.is_disabled()
}

fn tree_node(rt: &Runtime<EditorWindow>, path_end: &str) -> serde_json::Value {
    cv_widgets::tree::element_tree(rt)["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["path"].as_str().is_some_and(|p| p.ends_with(path_end)))
        .cloned()
        .unwrap_or_else(|| panic!("no node at …{path_end}"))
}

#[test]
fn save_undo_and_redo_are_disabled_until_there_is_something_to_do() {
    let ses = session();
    let buf = ses.borrow_mut().open("p.md", "x", None);
    let mut rt = window(&ses, 1, buf);
    settle(&mut rt);
    for k in ["editor-save", "editor-undo", "editor-redo"] {
        assert!(a11y_disabled(&rt, k), "{k} at rest");
    }
    caret(&mut rt, 1);
    type_str(&mut rt, "y");
    assert!(!a11y_disabled(&rt, "editor-save"), "dirty buffer can save");
    assert!(!a11y_disabled(&rt, "editor-undo"), "an edit can be undone");
    assert!(a11y_disabled(&rt, "editor-redo"), "nothing to redo yet");
    click(&mut rt, "editor-undo");
    assert!(
        !a11y_disabled(&rt, "editor-redo"),
        "the undone edit can be redone"
    );
}

#[test]
fn held_save_presses_and_shrinks_unless_the_theme_reduces_motion() {
    for reduced in [false, true] {
        let ses = session();
        let buf = ses.borrow_mut().open("p.md", "x", None);
        let theme = Theme::for_mode(cv_model::theme::Mode::Dark, reduced);
        let mut rt = editor::runtime(EditorWindow::new(WindowId(1), ses.clone(), buf, theme));
        caret(&mut rt, 1);
        type_str(&mut rt, "y");
        let (x, y) = rt.find("editor-save").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        settle(&mut rt);
        let held = tree_node(&rt, "/editor-save");
        assert!(held["press"].as_f64().unwrap_or(0.0) > 0.0, "{held}");
        let scale = held["scale"].as_f64().unwrap_or(1.0);
        if reduced {
            assert_eq!(scale, 1.0, "reduced motion keeps scale 1: {held}");
        } else {
            assert!(scale < 1.0, "a held press shrinks: {held}");
        }
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert!(tree_node(&rt, "/editor-save").get("scale").is_none());
    }
}

#[test]
fn discard_and_close_wears_the_danger_tone() {
    let (_ses, _buf, rt, _dir) = dirty_closed_window();
    let danger = cv_widgets::theme::color(Theme::dark().colors.error).hex();
    let discard = tree_node(&rt, "/editor-close-discard/label");
    assert_eq!(discard["color"], danger.as_str(), "{discard}");
    let keep = tree_node(&rt, "/editor-close-cancel/label");
    assert_ne!(keep["color"], danger.as_str(), "{keep}");
}

#[test]
fn the_close_prompt_is_a_modal_dialog_that_escape_dismisses_into_editing() {
    let (ses, buf, mut rt, _dir) = dirty_closed_window();
    assert_eq!(tree_node(&rt, "/editor-close-dialog")["role"], "dialog");
    assert!(
        rt.find("editor-close-scrim").is_some(),
        "a scrim covers the editor"
    );
    rt.key(cv_widgets::keys::parse("esc").remove(0));
    settle(&mut rt);
    assert_eq!(rt.state.closing, editor::Closing::Open);
    assert!(rt.find("editor-close-prompt").is_none());
    assert_eq!(rt.shell_request, None);
    assert!(
        ses.borrow().is_dirty(buf),
        "keeping on editing loses nothing"
    );
}

#[test]
fn completion_floats_under_the_caret_and_marks_what_tab_accepts() {
    let json =
        std::fs::read_to_string(repo().join("fixtures/editor/captures/parity/completion.json"))
            .unwrap();
    let ses = session();
    ses.borrow_mut().completion = Some(CompletionIndex::parse(&json).unwrap());
    let buf = ses
        .borrow_mut()
        .open("content/new.md", "---\ntitle: New\n---\nSee ", None);
    let mut rt = window(&ses, 1, buf);
    let end = rt.state.body.text.len();
    caret(&mut rt, end);
    type_str(&mut rt, "[[gu");
    let (at, _) = rt
        .presented("completion-anchor")
        .expect("anchored to the caret");
    let (list, _) = rt.presented("completion").expect("completion list");
    let (field, _) = rt.presented("editor-body").unwrap();
    assert!(
        list[1] >= at[1] + at[3],
        "below the caret line: {list:?} {at:?}"
    );
    assert!(
        (list[0] - at[0]).abs() < 1.0 && list[0] > field[0],
        "starts at the caret, not the field's edge: {list:?} {at:?} {field:?}"
    );
    let selection = cv_widgets::theme::color(Theme::dark().colors.selection).hex();
    assert_eq!(tree_node(&rt, "/complete-0")["fill"], selection.as_str());
    assert!(rt.find("complete-tab").is_some(), "the Tab target says so");
    rt.key(cv_widgets::keys::parse("tab").remove(0));
    settle(&mut rt);
    assert_eq!(rt.state.body.text, "See [[guide]]");
}

#[test]
fn a_stale_problem_card_is_dimmed_and_no_longer_jumps() {
    let ses = session();
    let buf = ses.borrow_mut().open("page.md", &broken_page(), None);
    let mut rt = window(&ses, 1, buf);
    let (build, diags) = stub_build("broken-wikilink");
    ses.borrow_mut().ingest_build(build, &diags);
    settle(&mut rt);
    let error = cv_widgets::theme::color(Theme::dark().colors.error).hex();
    assert_eq!(tree_node(&rt, "/problem-0")["role"], "button");
    assert_eq!(
        tree_node(&rt, "/problem-0/diag-rail")["fill"],
        error.as_str()
    );
    assert_eq!(tree_node(&rt, "/gutter-6/dot")["fill"], error.as_str());

    caret(&mut rt, 0);
    type_str(&mut rt, "x");
    let dim = cv_widgets::theme::color(Theme::dark().colors.text_dim).hex();
    assert_ne!(tree_node(&rt, "/problem-0")["role"], "button");
    assert_eq!(tree_node(&rt, "/problem-0/diag-rail")["fill"], dim.as_str());
    assert!(
        tree_node(&rt, "/gutter-6/dot").get("fill").is_none(),
        "a stale mark is an outline"
    );
    let before = rt.state.body.range();
    click(&mut rt, "problem-0");
    assert_eq!(
        rt.state.body.range(),
        before,
        "stale spans are not jumped to"
    );
}
