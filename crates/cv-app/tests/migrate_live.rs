//! Live smoke against a real `boris-migration-lab` (ignored by default):
//!
//! ```sh
//! CV_MIGRATION_LAB_BIN=<lab> CV_MIGRATION_LAB_FIXTURES=<lab checkout>/fixtures \
//!   cargo test -p cv-app --test migrate_live -- --ignored
//! ```
//!
//! `CV_MIGRATE_LIVE_ROOT=<dir>` keeps the workspace so the app can be
//! launched against it (`--project <dir>`).

use cv_app::migrate::{DiskPort, locate, run_lab};
use cv_engine::lab as engine_lab;
use cv_engine::proc::CancelToken;
use cv_model::modules::migrate::{LabState, MigratePort, RunStatus};
use std::path::PathBuf;

const MODES: &[(&str, &str, &str)] = &[
    ("hugo", "--root", "mini-hugo"),
    ("jekyll", "--root", "mini-jekyll"),
    ("substack", "--root", "mini-substack"),
    ("enex", "--root", "mini-enex"),
    ("obsidian", "--vault", "mini-obsidian"),
    ("ghost", "--root", "mini-ghost"),
    ("mkdocs", "--root", "mini-mkdocs"),
    ("mastodon", "--root", "mini-mastodon"),
];

#[test]
#[ignore = "needs a real boris-migration-lab"]
fn real_lab_runs_project_like_the_captures() {
    let fixtures = PathBuf::from(std::env::var_os("CV_MIGRATION_LAB_FIXTURES").expect("fixtures"));
    let keep = std::env::var_os("CV_MIGRATE_LIVE_ROOT").map(PathBuf::from);
    let tmp = tempfile::tempdir().unwrap();
    let root = keep.unwrap_or_else(|| tmp.path().to_path_buf());
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let lab = engine_lab::locate(
        &engine_lab::locator_from_env(&root),
        &root,
        engine_lab::PINNED,
    )
    .expect("pinned lab");
    for (i, (mode, flag, input)) in MODES.iter().enumerate() {
        let rec = run_lab(
            &root,
            &format!("{}-{mode}", cv_app::migrate::now_ms() + i as i64),
            &lab,
            engine_lab::mode(mode).unwrap(),
            vec![(flag.to_string(), fixtures.join(input))],
            Vec::new(),
            &CancelToken::new(),
        )
        .unwrap();
        assert_eq!(rec.refused, None, "{mode}");
        assert_eq!(
            rec.finished.as_ref().unwrap().exit,
            cv_store::imports::FinishedExit::Ok,
            "{mode}"
        );
    }
    let state = locate(&root);
    assert!(matches!(state, LabState::Located { .. }), "{state:?}");
    let imports = DiskPort::open(&root, state).load();
    assert_eq!(imports.runs.len(), MODES.len());
    for r in &imports.runs {
        assert_eq!(r.status, RunStatus::Ok, "{}", r.id);
        assert_eq!(r.problem, None, "{}", r.id);
        assert!(r.format.is_some(), "{}", r.id);
        assert!(!r.counts.is_empty(), "{}", r.id);
    }
}

/// The inventory-first modes the wizard exposes must really decode. Other
/// families remain intentionally out of scope until their own evidence widens
/// the wizard.
#[test]
#[ignore = "needs a real boris-migration-lab"]
fn real_inventory_modes_decode_with_count_evidence() {
    let fixtures = PathBuf::from(std::env::var_os("CV_MIGRATION_LAB_FIXTURES").expect("fixtures"));
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let lab = engine_lab::locate(
        &engine_lab::locator_from_env(&root),
        &root,
        engine_lab::PINNED,
    )
    .expect("pinned lab");

    // The exposed inventory-first families and their fixture inputs.
    let cases: &[(&str, &str, &str)] = &[
        ("hugo-inventory", "--root", "mini-hugo"),
        ("jekyll-inventory", "--root", "mini-jekyll"),
        ("substack-inventory", "--root", "mini-substack"),
        ("enex-inventory", "--root", "mini-enex"),
        ("ghost-inventory", "--root", "mini-ghost"),
        ("mkdocs-inventory", "--root", "mini-mkdocs"),
        ("mastodon-inventory", "--root", "mini-mastodon"),
    ];
    for (i, (mode, flag, input)) in cases.iter().enumerate() {
        let spec = engine_lab::mode(mode).unwrap();
        // Sanity: this mode is actually exposed through the wizard projection.
        assert!(
            cv_app::migrate::modes().iter().any(|m| m.name == *mode),
            "{mode} must remain projected"
        );
        let input = fixtures.join(input);
        let rec = run_lab(
            &root,
            &format!("{}-{mode}", cv_app::migrate::now_ms() + i as i64),
            &lab,
            spec,
            vec![(flag.to_string(), input)],
            Vec::new(),
            &CancelToken::new(),
        )
        .unwrap();
        assert_eq!(rec.refused, None, "{mode}");
        assert_eq!(
            rec.finished.as_ref().unwrap().exit,
            cv_store::imports::FinishedExit::Ok,
            "{mode}"
        );
    }
    let imports = DiskPort::open(&root, locate(&root)).load();
    assert_eq!(imports.runs.len(), cases.len());
    for r in &imports.runs {
        assert_eq!(r.status, RunStatus::Ok, "{}", r.id);
        assert_eq!(r.problem, None, "{} must decode", r.id);
        assert!(
            r.count_evidence,
            "{} must carry positive count evidence",
            r.id
        );
    }
}

/// The wizard projection is an explicit evidence-backed allowlist:
/// `wordpress` (file input), `obsidian` (vault input, direct emit), and
/// `hugo`, `jekyll`, `substack`, `enex`, `ghost`, `mkdocs`, and `mastodon`
/// (folder inputs, inventory first).
/// Every other emitting mode — even ones whose inventory contracts exist —
/// stays unprojected until its own evidence widens the wizard. The paired
/// inventory companions remain projected internally but are never standalone
/// emitting choices.
#[test]
fn the_projection_is_the_evidence_backed_emitter_allowlist() {
    let projected: Vec<_> = cv_app::migrate::modes()
        .into_iter()
        .map(|m| m.name)
        .collect();
    let mut emitters: Vec<_> = projected
        .iter()
        .filter(|m| !m.ends_with("-inventory"))
        .cloned()
        .collect();
    emitters.sort();
    assert_eq!(
        emitters,
        [
            "enex",
            "ghost",
            "hugo",
            "jekyll",
            "mastodon",
            "mkdocs",
            "obsidian",
            "substack",
            "wordpress"
        ],
        "exactly the evidence-backed emitters are projected"
    );
    for companion in [
        "hugo-inventory",
        "jekyll-inventory",
        "substack-inventory",
        "enex-inventory",
        "ghost-inventory",
        "mkdocs-inventory",
        "mastodon-inventory",
    ] {
        assert!(
            projected.iter().any(|m| m == companion),
            "{companion} stays projected internally as its emitter's companion"
        );
    }
    for hidden in [
        "atproto",
        "tinderbox",
        "atproto-inventory",
        "tinderbox-inventory",
    ] {
        assert!(
            !projected.iter().any(|m| m == hidden),
            "{hidden} must not be projected without wizard evidence"
        );
    }
}
