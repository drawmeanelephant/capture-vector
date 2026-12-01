//! Pane chrome: depth order, sticky headers, the inspector's edge
//! transition, the advisory sketch frame and centred empty states.

use cv_app::{SCENES, init};
use cv_model::panes::ShellPane;
use cv_model::theme::Rgba;
use cv_widgets::harness::Harness;
use cv_widgets::keys;

fn scene(name: &str) -> Harness {
    let (_, f) = SCENES
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("no scene {name}"));
    let mut wb = init();
    f(&mut wb);
    Harness::new(wb)
}

/// What these tests read of one mounted element.
struct Seen {
    path: String,
    text: Option<String>,
    rect: [f32; 4],
    radius: f32,
    stuck: f32,
}

fn el(h: &Harness, key: &str) -> Seen {
    let e =
        h.rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
            .unwrap_or_else(|| panic!("{key} not mounted"));
    Seen {
        path: e.path,
        text: e.text,
        rect: e.rect,
        radius: e.radius,
        stuck: e.stuck,
    }
}

fn fill(h: &Harness, key: &str) -> String {
    let n = h.tree()["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["key"] == key)
        .unwrap_or_else(|| panic!("{key} not in the tree"))
        .clone();
    n["fill"].as_str().unwrap_or_default().to_string()
}

fn luma(c: Rgba) -> f32 {
    0.2126 * f32::from(c.0) + 0.7152 * f32::from(c.1) + 0.0722 * f32::from(c.2)
}

#[test]
fn the_reading_pane_is_the_raised_surface_in_both_modes() {
    for name in ["pages", "light"] {
        let h = scene(name);
        let c = h.state().theme.colors.clone();
        assert_eq!(fill(&h, "rail"), c.rail.hex(), "{name}");
        for side in ["nav", "list-pane", "inspector"] {
            assert_eq!(fill(&h, side), c.bg.hex(), "{name}: {side}");
        }
        assert_eq!(fill(&h, "reading"), c.pane.hex(), "{name}");
        assert!(
            luma(c.rail) < luma(c.bg) && luma(c.bg) < luma(c.pane),
            "{name}"
        );
    }
}

#[test]
fn the_reading_header_sticks_while_the_page_scrolls() {
    let mut h = scene("pages");
    assert_eq!(el(&h, "reading-head").stuck, 0.0);
    let [x, y, w, hh] = el(&h, "reading-scroll").rect;
    // Negative deltas scroll toward the end, as a wheel turned down does.
    h.rt.wheel(x + w / 2.0, y + hh / 2.0, -240.0);
    h.settle();
    let head = el(&h, "reading-head");
    assert!(
        head.stuck > 0.0,
        "the header holds its place: {}",
        head.stuck
    );
    assert_eq!(head.rect[1], y, "pinned to the top of the pane");
}

#[test]
fn the_draft_sketch_is_framed_and_labelled_advisory() {
    let h = scene("pages");
    let t = h.state().theme.clone();
    assert_eq!(el(&h, "sketch").radius, t.shape.md);
    let label = el(&h, "sketch-label");
    let texts: Vec<String> =
        h.rt.elements()
            .into_iter()
            .filter(|e| e.path.starts_with(&label.path))
            .filter_map(|e| e.text)
            .collect();
    assert_eq!(texts, ["Draft sketch · advisory"]);
    let title = el(&h, "reading-title");
    assert!(
        title.rect[1] < label.rect[1],
        "the reading title, not the sketch, leads the pane"
    );
}

/// How far `inner`'s centre sits from `outer`'s, x and y.
fn off_centre(h: &Harness, inner: &str, outer: &str) -> (f32, f32) {
    let [ix, iy, iw, ih] = el(h, inner).rect;
    let [ox, oy, ow, oh] = el(h, outer).rect;
    (
        (ix + iw / 2.0 - (ox + ow / 2.0)).abs(),
        (iy + ih / 2.0 - (oy + oh / 2.0)).abs(),
    )
}

#[test]
fn empty_panes_centre_a_glyph_title_and_hint() {
    let h = scene("empty");
    for (state, pane) in [("list-empty", "list-pane"), ("reading-empty", "reading")] {
        let (dx, dy) = off_centre(&h, &format!("{state}-title"), pane);
        // Workspace actions sit under the list empty state, so its title
        // intentionally rides higher than an actionless reading empty state.
        let dy_limit = if state == "list-empty" { 50.0 } else { 40.0 };
        assert!(dx < 1.0 && dy < dy_limit, "{state}: off by {dx} {dy}");
    }
    let hint = el(&h, "list-empty-hint").text.unwrap();
    assert_eq!(hint, "Open a workspace with ⇧⌘O");
    assert_eq!(
        el(&h, "reading-empty-title").text.as_deref(),
        Some("Nothing selected")
    );
}

/// The inspector's left edge one frame after it opens, and once settled.
fn inspector_entry(name: &str) -> (f32, f32) {
    let mut h = scene(name);
    h.script(&["key:mod+i"]);
    assert!(!h.state().inspector_open);
    for ev in keys::parse("mod+i") {
        h.rt.key(ev);
    }
    h.rt.frame(1.0 / 60.0);
    let first = el(&h, "inspector").rect[0];
    h.settle();
    (first, el(&h, "inspector").rect[0])
}

#[test]
fn the_inspector_slides_in_from_its_edge_unless_motion_is_reduced() {
    let (first, settled) = inspector_entry("canary");
    assert!(
        first > settled,
        "enters from the right: {first} vs {settled}"
    );
    let (first, settled) = inspector_entry("light");
    assert_eq!(first, settled, "reduced motion lands at once");
}

fn find_a11y<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    if v["key"] == key {
        return Some(v);
    }
    v["children"]
        .as_array()?
        .iter()
        .find_map(|c| find_a11y(c, key))
}

fn a11y_actions(v: &serde_json::Value) -> Vec<&str> {
    v["actions"].as_array().map_or(Vec::new(), |a| {
        a.iter().filter_map(|x| x.as_str()).collect()
    })
}

fn drag(h: &mut Harness, key: &str, dx: f32) {
    let (x, y) = h.rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x + dx, y);
    h.rt.pointer_up(x + dx, y);
    h.settle();
}

fn double_press(h: &mut Harness, key: &str) {
    let (x, y) = h.rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    for _ in 0..2 {
        h.rt.pointer_down(x, y);
        h.rt.pointer_up(x, y);
    }
    h.settle();
}

#[test]
fn pane_grips_are_accessible_splitters_with_ranges_and_steps() {
    let h = scene("pages");
    let tree = h.rt.accessibility_json();
    for (key, pane, name) in [
        ("nav-grip", ShellPane::Nav, "navigation pane"),
        ("list-grip", ShellPane::List, "list pane"),
        ("inspector-grip", ShellPane::Inspector, "inspector pane"),
    ] {
        let e =
            h.rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} not mounted"));
        assert_eq!(e.role, "separator");
        assert_eq!(e.label.as_deref(), Some(name));
        assert!(e.help.as_deref().is_some_and(|h| h.contains("8-point")));
        assert_eq!(e.rect[2], h.state().theme.spacing.pane_grip_w);

        let node = find_a11y(&tree, key).unwrap_or_else(|| panic!("{key} not in a11y tree"));
        assert_eq!(node["role"].as_str(), Some("splitter"), "{key}");
        assert_eq!(node["name"].as_str(), Some(name), "{key}");
        assert_eq!(node["orientation"].as_str(), Some("vertical"), "{key}");
        let (min, max) = h.state().panes.bounds(pane, 1280.0, true);
        let want = serde_json::json!([
            h.state().panes.widths(1280.0, true).get(pane),
            min,
            max,
            8.0
        ]);
        assert_eq!(node["range"], want, "{key}");
        for action in ["increment", "decrement", "set-value"] {
            assert!(a11y_actions(node).contains(&action), "{key}: {action}");
        }
    }
}

#[test]
fn dragging_list_and_inspector_grips_resizes_in_the_expected_directions() {
    let mut h = scene("pages");
    let list0 = el(&h, "list-pane").rect[2];
    let reading0 = el(&h, "reading").rect[2];
    drag(&mut h, "list-grip", 48.0);
    let list1 = el(&h, "list-pane").rect[2];
    let reading1 = el(&h, "reading").rect[2];
    assert_eq!(list1, list0 + 48.0, "list follows the pointer");
    assert_eq!(
        reading1,
        reading0 - 48.0,
        "the reading pane gives up the same width"
    );
    assert_eq!(h.state().panes.preferred(ShellPane::List), list1);

    let inspector0 = el(&h, "inspector").rect[2];
    drag(&mut h, "inspector-grip", -32.0);
    let inspector1 = el(&h, "inspector").rect[2];
    assert_eq!(
        inspector1,
        inspector0 + 32.0,
        "dragging the trailing grip left widens the inspector"
    );
    assert_eq!(h.state().panes.preferred(ShellPane::Inspector), inspector1);
}

#[test]
fn pane_drags_cancel_cleanly_and_double_press_restores_the_default() {
    let mut h = scene("pages");
    let start = h.state().panes.preferred(ShellPane::List);
    let (x, y) = h.rt.find("list-grip").expect("list grip");
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x + 56.0, y);
    h.settle();
    assert_eq!(h.state().panes.preferred(ShellPane::List), start + 56.0);
    h.rt.cancel_pointer();
    h.settle();
    assert_eq!(
        h.state().panes.preferred(ShellPane::List),
        start,
        "a cancelled gesture restores its exact drag-start width"
    );

    drag(&mut h, "list-grip", 56.0);
    assert_eq!(h.state().panes.preferred(ShellPane::List), start + 56.0);
    double_press(&mut h, "list-grip");
    assert_eq!(
        h.state().panes.preferred(ShellPane::List),
        h.state().theme.spacing.list_w,
        "double press restores the theme default"
    );
}

#[test]
fn arrow_keys_resize_a_focused_grip_in_eight_point_steps() {
    let mut h = scene("pages");
    assert!(h.click("list-grip"));
    let focused =
        h.rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key);
    assert_eq!(focused.as_deref(), Some("list-grip"));
    let start = h.state().panes.preferred(ShellPane::List);
    h.key("right");
    assert_eq!(h.state().panes.preferred(ShellPane::List), start + 8.0);
    h.key("left");
    h.key("left");
    assert_eq!(h.state().panes.preferred(ShellPane::List), start - 8.0);
}

#[test]
fn list_rows_use_two_lines_start_below_the_top_inset_and_keep_page_paths_primary() {
    let h = scene("pages");
    let viewport = el(&h, "list-viewport").rect;
    let first = el(&h, "row-index.md");
    assert_eq!(
        first.rect[1] - viewport[1],
        h.state().theme.spacing.section_top_inset
    );
    assert_eq!(first.rect[3], h.state().theme.spacing.list_row_h);

    let row_path = first.path.clone();
    let texts: Vec<_> =
        h.rt.elements()
            .into_iter()
            .filter(|e| e.path.starts_with(&row_path))
            .filter_map(|e| e.text)
            .collect();
    assert_eq!(texts[0], "index.md", "the path is the primary line");
    assert!(
        texts.iter().any(|t| t == "My Boris Site · 2 satellites"),
        "the human title stays as secondary detail: {texts:?}"
    );

    let key = "row-guides/getting-started.md";
    let row = el(&h, key);
    let els = h.rt.elements();
    let path_text = els
        .iter()
        .filter(|e| e.path.starts_with(&row.path))
        .find(|e| e.text.as_deref() == Some("  guides/getting-started.md"))
        .expect("primary page path text");
    assert!(
        !path_text.text_cut,
        "the ordinary page path is not truncated: {:?}",
        path_text.rect
    );
    assert!(
        path_text.rect[2] > h.state().theme.spacing.list_w * 0.25,
        "the primary line gets the row width, not the old detail cap"
    );
}

#[test]
fn compressed_pane_drags_and_steps_follow_the_rendered_width() {
    let narrow = || {
        let (_, f) = SCENES.iter().find(|(n, _)| *n == "pages").unwrap();
        let mut wb = init();
        f(&mut wb);
        Harness::with_size(wb, (960.0, 800.0))
    };

    let mut h = narrow();
    let list0 = el(&h, "list-pane").rect[2];
    assert_eq!(list0, 288.0);
    drag(&mut h, "list-grip", 8.0);
    assert_eq!(el(&h, "list-pane").rect[2], list0 + 8.0);
    assert_eq!(h.state().panes.preferred(ShellPane::List), 320.0);

    let mut h = narrow();
    let inspector0 = el(&h, "inspector").rect[2];
    assert_eq!(inspector0, 228.0);
    drag(&mut h, "inspector-grip", -8.0);
    assert_eq!(el(&h, "inspector").rect[2], inspector0 + 8.0);

    let mut h = narrow();
    assert!(h.click("list-grip"));
    h.key("left");
    assert_eq!(el(&h, "list-pane").rect[2], 280.0);
    h.key("right");
    assert_eq!(el(&h, "list-pane").rect[2], 288.0);
    assert_eq!(h.state().panes.preferred(ShellPane::List), 320.0);

    let mut h = narrow();
    assert!(h.click("inspector-grip"));
    h.key("left");
    assert_eq!(el(&h, "inspector").rect[2], 220.0);
    h.key("right");
    assert_eq!(el(&h, "inspector").rect[2], 228.0);
    assert_eq!(h.state().panes.preferred(ShellPane::Inspector), 260.0);

    let (_, f) = SCENES.iter().find(|(n, _)| *n == "pages").unwrap();
    let mut wb = init();
    f(&mut wb);
    let mut h = Harness::with_size(wb, (938.0, 800.0));
    assert_eq!(el(&h, "list-pane").rect[2], 280.0);
    drag(&mut h, "list-grip", 8.0);
    assert_eq!(el(&h, "list-pane").rect[2], 280.0);
}

#[test]
fn narrow_windows_compress_side_panes_before_erasing_reading() {
    let (_, f) = SCENES.iter().find(|(n, _)| *n == "pages").unwrap();
    let mut wb = init();
    f(&mut wb);
    wb.panes.set_width(ShellPane::Nav, 280.0, 1600.0, true);
    wb.panes.set_width(ShellPane::List, 520.0, 1600.0, true);
    wb.panes
        .set_width(ShellPane::Inspector, 420.0, 1600.0, true);
    let mut h = Harness::with_size(wb, (960.0, 800.0));
    let list_before = el(&h, "list-pane").rect[2];
    drag(&mut h, "list-grip", 10_000.0);
    assert!(
        el(&h, "list-pane").rect[2] >= list_before,
        "a compressed drag never moves backwards"
    );
    let reading = el(&h, "reading").rect[2];
    assert!(
        reading >= h.state().theme.spacing.reading_min_w - 0.5,
        "reading survives at the minimum window width: {reading}"
    );
    for key in ["nav", "list-pane", "inspector"] {
        assert!(el(&h, key).rect[2] > 0.0, "{key} remains visible");
    }
}
