//! Headless scale evidence for the graph navigation surface at the #228
//! floor: 5,000 nodes / 30,000 semantic relations / a 60-satellite trunk.
//! The input is deterministic in-memory synthetic data, not a Boris capture
//! or a hand-authored Boris JSON fixture.

use cv_app::init;
use cv_model::dialog::{DialogAnswer, Value};
use cv_model::module::ProjectSnapshot;
use cv_model::modules::graph::SEARCH_COMMAND;
use cv_model::viewport::{MAX_MOUNTED_EDGES, MAX_MOUNTED_NODES, ViewportInput};
use cv_model::workbench::Workbench;
use cv_widgets::harness::Harness;
use cv_widgets::keys;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAMES: usize = 90;
const SEARCHES: usize = 30;
const FOCUS_CHANGES: usize = 40;

fn graph_workbench(nodes: usize) -> Workbench {
    let graph = cv_fixtures::graph_scale::synthetic_graph(nodes);
    let mut wb = init();
    wb.load_snapshot(&ProjectSnapshot {
        epoch: 1,
        ir_graph: Some(Arc::new(graph)),
        ..Default::default()
    });
    let graph_index = wb.registry.index_of("graph").expect("graph registered");
    wb.activate(graph_index);
    wb.set_nav("corpus");
    wb
}

fn mounted_graph_rows(h: &Harness) -> usize {
    h.rt.elements()
        .iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|key| key.starts_with("row-page-"))
        })
        .count()
}

fn mounted_viewport_nodes(h: &Harness) -> usize {
    h.rt.elements()
        .iter()
        .filter(|e| {
            e.key.as_deref().is_some_and(|key| {
                key.starts_with("graph-node:") || key.starts_with("graph-cluster:")
            })
        })
        .count()
}

fn assert_viewport_bounded(h: &Harness) {
    let mounted = mounted_viewport_nodes(h);
    assert!(
        mounted <= MAX_MOUNTED_NODES,
        "viewport mounts {mounted} nodes/clusters, over cap {MAX_MOUNTED_NODES}"
    );
    assert!(
        h.rt.elements().len() < 700,
        "shell plus viewport element tree stays bounded: {}",
        h.rt.elements().len()
    );
}

fn graph_node_keys(h: &Harness) -> BTreeSet<String> {
    h.rt.elements()
        .into_iter()
        .filter_map(|e| e.key)
        .filter(|key| key.starts_with("graph-node:"))
        .collect()
}

fn mounted_list_row_keys(h: &Harness) -> Vec<String> {
    h.rt.elements()
        .into_iter()
        .filter_map(|e| e.key)
        .filter(|key| key.starts_with("row-page-"))
        .collect()
}

fn click_first_mounted_list_row(h: &mut Harness) {
    let first =
        h.rt.elements()
            .into_iter()
            .find(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("row-page-"))
            })
            .expect("a graph row is mounted");
    let x = first.rect[0] + first.rect[2] / 2.0;
    let y = first.rect[1] + first.rect[3] / 2.0;
    h.rt.pointer_down(x, y);
    h.rt.pointer_up(x, y);
    h.settle();
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && a[0] + a[2] > b[0] && a[1] < b[1] + b[3] && a[1] + a[3] > b[1]
}

fn assert_visible_labels_do_not_overlap(h: &Harness) {
    let mut labelled: Vec<[f32; 4]> =
        h.rt.elements()
            .into_iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("graph-node:"))
            })
            .map(|e| e.rect)
            .filter(|rect| rect[2] > 30.0)
            .collect();
    labelled.sort_by(|a, b| (a[1], a[0]).partial_cmp(&(b[1], b[0])).unwrap());
    for (i, a) in labelled.iter().enumerate() {
        for b in &labelled[i + 1..] {
            assert!(
                !overlap(*a, *b),
                "visible dense-hub labels overlap: {a:?} intersects {b:?}"
            );
        }
    }
}

fn percentile(sorted: &[Duration], numerator: usize) -> Duration {
    sorted[sorted.len() * numerator / 100]
}

fn report(label: &str, mut times: Vec<Duration>) -> (Duration, Duration) {
    times.sort();
    let (min, p50, p95, max) = (
        times[0],
        percentile(&times, 50),
        percentile(&times, 95),
        times[times.len() - 1],
    );
    eprintln!(
        "graph-scale {label}: p50 {p50:?}, p95 {p95:?}, range {min:?}..{max:?}, {} runs",
        times.len()
    );
    (p50, p95)
}

fn scroll_cost(nodes: usize) -> Vec<Duration> {
    let mut h = Harness::new(graph_workbench(nodes));
    assert_eq!(h.state().list_len(), nodes);
    assert!(mounted_graph_rows(&h) > 0);
    assert!(mounted_graph_rows(&h) < 200);
    let (x, y) = h.rt.find("list-viewport").expect("graph list viewport");
    let mut times = Vec::new();
    let mut t = 1.0;
    for _ in 0..FRAMES {
        h.rt.wheel(x, y, -40.0);
        t += 1.0 / 60.0;
        let start = Instant::now();
        h.rt.frame(t);
        times.push(start.elapsed());
        assert!(mounted_graph_rows(&h) < 200, "scroll mounts stay bounded");
    }
    assert_ne!(
        h.rt.elements()
            .into_iter()
            .filter_map(|e| e.key)
            .find(|key| key.starts_with("row-page-"))
            .as_deref(),
        Some("row-page-00000"),
        "the scroll input moved through the corpus"
    );
    times
}

fn answer_search(h: &mut Harness, needle: &str) {
    let mut values = BTreeMap::new();
    values.insert("page".to_string(), Value::Text(needle.into()));
    let answer = DialogAnswer {
        action: Some("apply".into()),
        context: None,
        values,
        secret: None,
    };
    let index = h
        .state()
        .registry
        .index_of("graph")
        .expect("graph registered");
    let intents = h
        .state_mut()
        .registry
        .entry_mut(index)
        .and_then(|m| m.dialog_handler())
        .expect("graph answers search dialogs")
        .answer(SEARCH_COMMAND, &answer);
    for intent in intents {
        h.state_mut().apply(intent);
    }
}

fn pan_cost(nodes: usize) -> Vec<Duration> {
    let mut h = Harness::new(graph_workbench(nodes));
    assert_viewport_bounded(&h);
    let (x, y) = h.rt.find("graph-canvas").expect("graph canvas mounted");
    let initial = h.state().active_viewport().expect("viewport").camera.center;
    let mut times = Vec::new();
    let mut t = 1.0;
    for _ in 0..FRAMES {
        h.rt.wheel_xy(x, y, 36.0, 24.0);
        t += 1.0 / 60.0;
        let start = Instant::now();
        h.rt.frame(t);
        times.push(start.elapsed());
        assert_viewport_bounded(&h);
    }
    assert_ne!(
        h.state().active_viewport().expect("viewport").camera.center,
        initial,
        "wheel/trackpad input panned the graph camera"
    );
    times
}

fn zoom_cost(nodes: usize) -> Vec<Duration> {
    let mut h = Harness::new(graph_workbench(nodes));
    assert_viewport_bounded(&h);
    assert!(h.rt.find("graph-control-in").is_some());
    assert!(h.rt.find("graph-control-out").is_some());
    let mut times = Vec::new();
    let mut t = 1.0;
    let mut changed = 0usize;
    for i in 0..SEARCHES {
        let key = if i < SEARCHES / 2 {
            "graph-control-in"
        } else {
            "graph-control-out"
        };
        let (x, y) = h.rt.find(key).expect("zoom control mounted");
        let before = h.state().active_viewport().expect("viewport").camera.zoom;
        h.rt.pointer_down(x, y);
        h.rt.pointer_up(x, y);
        t += 1.0 / 60.0;
        let start = Instant::now();
        h.rt.frame(t);
        times.push(start.elapsed());
        let after = h.state().active_viewport().expect("viewport").camera.zoom;
        changed += usize::from((after - before).abs() > f32::EPSILON);
        assert_viewport_bounded(&h);
    }
    assert_eq!(
        changed, SEARCHES,
        "every zoom control input changed the camera"
    );
    times
}

fn search_cost(nodes: usize) -> Vec<Duration> {
    let mut h = Harness::new(graph_workbench(nodes));
    let mut times = Vec::new();
    let mut t = 1.0;
    for i in 0..SEARCHES {
        let needle = if i % 2 == 0 { "page-004" } else { "page-000" };
        t += 1.0 / 60.0;
        let start = Instant::now();
        answer_search(&mut h, needle);
        h.rt.frame(t);
        times.push(start.elapsed());
        assert_eq!(h.state().active_nav(), Some("search"));
        assert!(
            h.state().list_len() > 0,
            "search matched pages rather than exiting early"
        );
        assert!(mounted_graph_rows(&h) < 200, "search mounts stay bounded");
    }
    times
}

fn focus_cost(nodes: usize) -> Vec<Duration> {
    let mut h = Harness::new(graph_workbench(nodes));
    h.state_mut().select_key("page-00000");
    h.settle();
    let mut times = Vec::new();
    let mut t = 1.0;
    for i in 0..FOCUS_CHANGES {
        let token = if i % 2 == 0 { "right" } else { "left" };
        t += 1.0 / 60.0;
        let start = Instant::now();
        for event in keys::parse(token) {
            h.rt.key(event);
        }
        h.rt.frame(t);
        times.push(start.elapsed());
        let want = if i % 2 == 0 {
            "page-00001"
        } else {
            "page-00000"
        };
        assert_eq!(
            h.state().selected_key(),
            Some(want),
            "focus changed through graph hierarchy"
        );
        assert!(mounted_graph_rows(&h) < 200, "focus mounts stay bounded");
        assert_viewport_bounded(&h);
    }
    times
}

fn assert_cost(label: &str, big: Vec<Duration>, small: Vec<Duration>, linear: bool) {
    let (big_p50, big_p95) = report(label, big);
    let (small_p50, _) = report(&format!("{label} 500-node baseline"), small);
    if cfg!(debug_assertions) {
        if linear {
            // Search necessarily scans the corpus. The debug gate rejects worse
            // than linear behavior while allowing the exact 10x size ratio.
            assert!(
                big_p50 < small_p50 * 24 + Duration::from_millis(5),
                "{label}: 5k cost {big_p50:?} vs 500-node {small_p50:?} suggests superlinear work"
            );
        } else {
            assert!(
                big_p50 < small_p50 * 2 + Duration::from_millis(5),
                "{label}: 5k frame {big_p50:?} vs 500-node {small_p50:?} — cost scales with corpus length"
            );
        }
    } else {
        let budget = Duration::from_micros(16_667);
        assert!(
            big_p95 < budget,
            "{label}: p95 input+frame cost {big_p95:?} over {budget:?}"
        );
    }
}

#[test]
fn activating_a_neighborhood_sibling_rekeys_same_count_rows_before_pointer_selection() {
    let mut wb = graph_workbench(10);
    wb.set_nav("neighborhood");
    wb.select_key("page-00001");
    let mut h = Harness::with_size(wb, (1800.0, 800.0));
    assert_eq!(h.state().list_len(), 10);
    assert_eq!(
        mounted_list_row_keys(&h)[..3],
        ["row-page-00001", "row-page-00000", "row-page-00002"]
    );

    assert!(h.click("graph-node:page-00007"));

    assert_eq!(h.state().list_len(), 10);
    assert_eq!(h.state().row(0).key, "page-00007");
    assert_eq!(
        mounted_list_row_keys(&h)[..3],
        ["row-page-00007", "row-page-00000", "row-page-00001"],
        "the mounted row order must follow the new focus before keyboard navigation"
    );
    click_first_mounted_list_row(&mut h);
    assert_eq!(h.state().selected_key(), Some("page-00007"));
}

#[test]
fn canvas_reorder_reclamps_selection_before_keyboard_navigation() {
    let mut wb = graph_workbench(10);
    wb.set_nav("neighborhood");
    wb.select_key("page-00001");
    let mut h = Harness::with_size(wb, (1800.0, 800.0));

    assert!(h.click("graph-node:page-00007"));
    assert_eq!(h.state().selected_key(), Some("page-00001"));
    assert_eq!(h.state().row(2).key, "page-00001");

    h.key("down");
    assert_eq!(
        h.state().selected_key(),
        Some("page-00002"),
        "canvas reordering also reconciles the existing selection's row index"
    );
}

#[test]
fn reselecting_the_shell_selected_row_after_canvas_focus_change_rekeys_rows() {
    let mut wb = graph_workbench(10);
    wb.set_nav("neighborhood");
    wb.select_key("page-00001");
    let mut h = Harness::with_size(wb, (1800.0, 800.0));

    assert!(h.click("graph-node:page-00007"));
    assert_eq!(h.state().selected_key(), Some("page-00001"));
    assert_eq!(h.state().row(0).key, "page-00007");
    assert_eq!(mounted_list_row_keys(&h)[0], "row-page-00007");

    assert!(h.click("row-page-00001"));
    assert_eq!(h.state().selected_key(), Some("page-00001"));
    assert_eq!(h.state().row(0).key, "page-00001");
    assert_eq!(
        mounted_list_row_keys(&h)[0],
        "row-page-00001",
        "reselecting the already-selected shell row still changes graph focus and row identity"
    );

    h.key("down");
    assert_eq!(
        h.state().selected_key(),
        Some("page-00000"),
        "selection synchronization keeps the selected key's post-reorder row index"
    );
}

#[test]
fn camera_only_viewport_input_does_not_invalidate_list_rows() {
    let mut wb = graph_workbench(10);
    let before = wb.list_revision();

    assert!(
        wb.viewport_input(ViewportInput::Resize {
            width: 900.0,
            height: 640.0,
        })
        .changed()
    );
    assert!(
        wb.viewport_input(ViewportInput::Pan { dx: 24.0, dy: 12.0 })
            .changed()
    );
    assert!(
        wb.viewport_input(ViewportInput::Zoom {
            factor: 1.2,
            x: 100.0,
            y: 100.0,
        })
        .changed()
    );
    for phase in [
        cv_model::viewport::ViewportDragPhase::Down,
        cv_model::viewport::ViewportDragPhase::Move,
        cv_model::viewport::ViewportDragPhase::Up,
    ] {
        assert!(
            wb.viewport_input(ViewportInput::DragPan {
                total_dx: 12.0,
                total_dy: 8.0,
                phase,
            })
            .changed()
        );
    }

    assert!(wb.viewport_input(ViewportInput::Reset).changed());
    assert_eq!(wb.list_revision(), before);
}

#[test]
fn dense_trunk_neighborhood_at_scale_stays_bounded_and_inspectable() {
    let mut wb = graph_workbench(5_000);
    wb.set_nav("neighborhood");
    wb.select_key("page-00000");
    let mut h = Harness::new(wb);
    h.settle();

    assert_viewport_bounded(&h);
    let keys = graph_node_keys(&h);
    let satellite_keys = |keys: &BTreeSet<String>| {
        (1..=cv_fixtures::graph_scale::TRUNK_DIRECT_SATELLITES)
            .map(|i| format!("graph-node:{}", cv_fixtures::graph_scale::page_id(i)))
            .filter(|key| keys.contains(key))
            .collect::<BTreeSet<_>>()
    };
    let before_satellites = satellite_keys(&keys);
    assert!(
        before_satellites.len() >= 8,
        "several of the trunk's 60 direct satellites are inspectable at once; the rest are pannable: {}",
        before_satellites.len()
    );
    assert!(
        h.rt.elements().iter().all(|e| {
            !e.key
                .as_deref()
                .is_some_and(|key| key.starts_with("graph-cluster:"))
        }),
        "focused detail must not collapse the dense hub into aggregate clusters"
    );
    assert_visible_labels_do_not_overlap(&h);
    let model = h.state().active_viewport().expect("graph viewport model");
    assert!(
        model.status.contains("shown"),
        "viewport disclosure says what is shown: {}",
        model.status
    );

    let before_center = model.camera.center;
    let before_keys = keys;
    let (x, y) = h.rt.find("graph-canvas").expect("graph canvas mounted");
    h.rt.wheel_xy(x, y, -360.0, 0.0);
    h.settle();
    assert_viewport_bounded(&h);
    assert_visible_labels_do_not_overlap(&h);
    let after = h.state().active_viewport().expect("graph viewport model");
    assert_ne!(
        after.camera.center, before_center,
        "panning the dense hub moves the camera"
    );
    let after_keys = graph_node_keys(&h);
    assert_ne!(
        after_keys, before_keys,
        "panning the dense hub reveals a different bounded window"
    );
    let after_satellites = satellite_keys(&after_keys);
    assert!(
        after_satellites
            .iter()
            .any(|key| !before_satellites.contains(key)),
        "panning reveals previously hidden direct satellites"
    );
}

#[test]
fn corpus_fit_at_scale_keeps_overview_clusters_visible_and_inspectable() {
    let mut h = Harness::new(graph_workbench(5_000));
    let camera = |h: &Harness| h.state().active_viewport().unwrap().camera;
    let entry = camera(&h);
    for size in [cv_widgets::harness::SIZE, (960.0, 560.0)] {
        h.rt.set_viewport(size, 1.0);
        h.settle();
        assert!(h.click("graph-control-reset"));
        assert_viewport_bounded(&h);
        let fitted = h.state().active_viewport().unwrap();
        assert_eq!(fitted.hidden.in_region, 5_000);
        assert!(fitted.hidden.clusters > 0);
        assert!(fitted.edges.len() <= MAX_MOUNTED_EDGES);
        for node in &fitted.nodes {
            for axis in 0..2 {
                let half = node.size[axis] / 2.0;
                assert!(node.center[axis] - half >= 0.0);
                assert!(node.center[axis] + half <= fitted.viewport[axis]);
            }
        }
        let cluster = fitted.nodes.iter().find(|n| n.is_cluster()).unwrap();
        assert!(h.click(&format!("graph-{}", cluster.key)));
        assert!(camera(&h).zoom > fitted.camera.zoom);
        assert_viewport_bounded(&h);
        assert!(!graph_node_keys(&h).is_empty());
    }
    assert!(h.click("graph-control-reset"));
    assert!(camera(&h).zoom < entry.zoom);
}

#[test]
fn graph_scale_surface_interactions_have_bounded_mounts_and_frame_evidence() {
    let floor = cv_fixtures::graph_scale::synthetic_scale_graph();
    assert_eq!(floor.nodes.len(), 5_000);
    assert_eq!(floor.relations.len(), 30_000);
    let trunk_children = floor
        .nav
        .iter()
        .find(|entry| entry.id == "page-00000")
        .expect("trunk nav")
        .children
        .len();
    assert_eq!(trunk_children, 60);

    assert_cost("scroll", scroll_cost(5_000), scroll_cost(500), false);
    assert_cost("pan", pan_cost(5_000), pan_cost(500), true);
    assert_cost("zoom", zoom_cost(5_000), zoom_cost(500), true);
    assert_cost("search", search_cost(5_000), search_cost(500), true);
    assert_cost("focus", focus_cost(5_000), focus_cost(500), false);
    eprintln!(
        "graph-scale omissions: headless input/layout CPU measurements leave out GPU upload, \
         compositor presentation, OS input delivery, and real Boris capture cost. Pan uses \
         wheel/trackpad input on the canvas; zoom uses the mounted zoom controls across aggregate, compact and detail LODs. Camera planning \
         scans the immutable corpus projection linearly; mounted elements stay bounded. The corpus is \
         deterministic synthetic in-memory input, not a Boris capture."
    );
}

#[test]
fn a_shortest_path_at_scale_links_canvas_steps_to_the_page_selection() {
    let mut wb = graph_workbench(5_000);
    wb.select_key("page-00000");
    let mut h = Harness::new(wb);
    h.script(&[
        "key:mod+k",
        "key:text:shortest path",
        "key:enter",
        "key:text:page-04999",
        "key:enter",
    ]);
    assert_eq!(h.state().active_nav(), Some("path"));
    assert_eq!(h.state().list_len(), 2);
    assert_eq!(mounted_viewport_nodes(&h), 2);
    assert!(h.texts().iter().any(|s| s == "incoming · supersedes"));
    assert!(h.click("graph-node:page-04999"));
    assert_eq!(h.state().selected_key(), Some("page-04999"));
    h.key("up");
    assert_eq!(h.state().selected_key(), Some("page-00000"));
    assert_viewport_bounded(&h);
}

#[test]
fn walking_a_long_directed_path_reveals_the_selected_step_without_mounting_the_whole_route() {
    // Keep just the synthetic ring so reaching the last page takes 4,999 hops.
    let mut graph = cv_fixtures::graph_scale::synthetic_scale_graph();
    graph.relations.retain(|r| {
        let i = r
            .from
            .value
            .strip_prefix("page-")
            .unwrap()
            .parse::<usize>()
            .unwrap();
        r.to.value == cv_fixtures::graph_scale::page_id((i + 1) % 5_000)
    });
    let mut wb = init();
    wb.load_snapshot(&ProjectSnapshot {
        ir_graph: Some(Arc::new(graph)),
        ..Default::default()
    });
    wb.run_command("shell.goto.graph");
    wb.select_key("page-00000");
    let mut h = Harness::new(wb);
    h.script(&["cmd:graph.path", "key:text:page-04999"]);
    h.state_mut().dialog_field(2, Some(2));
    h.key("enter");
    assert_eq!(h.state().list_len(), 5_000);
    assert!(h.has("graph-node:page-00000"));
    assert_viewport_bounded(&h);
    h.state_mut().select_key("page-04999");
    h.settle();
    assert!(h.has("graph-node:page-04999"));
    assert!(!h.has("graph-node:page-00000"));
    assert!(mounted_graph_rows(&h) < 200);
    assert_viewport_bounded(&h);
}
