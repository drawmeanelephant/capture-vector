//! Derived-output and non-profile input authority partition regressions.

mod output_partition_support;

use cv_core::engine::{Engine, ExitClass};
use cv_engine::{EngineConfig, ProcessEngine};
use output_partition_support::{
    copy_tree, custom, partition_engine, partition_error, write_custom_profile, write_input_profile,
};
use std::path::Path;

#[test]
fn derived_stage_roots_are_output_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("content")).unwrap();
    cv_store::workspace_instance::ensure(&root).unwrap();
    write_input_profile(&root, Some("content"), "outstraße");
    let engine = partition_engine(&root, "content");

    let verb = custom(
        "build",
        &[
            "--input",
            "OUTSTRASSE.boris-stage",
            "--profile",
            "boris.json",
        ],
    );
    let err = partition_error(&engine, &verb).expect("partition refusal");
    assert!(
        err.contains("derived stage output") && err.contains("workspace content input"),
        "stage aliased with the effective input must refuse pre-spawn: {err}"
    );

    std::fs::write(
        root.join("boris.json"),
        r#"{
  "format": "boris-publication-profile", "schema_version": 1, "input": "content",
  "targets": [
    { "name": "a", "output": "OUTSTRASSE.boris-stage", "theme": "themes/boris" },
    { "name": "z", "output": "outstraße", "theme": "themes/boris" }
  ]
}"#,
    )
    .unwrap();
    let verb = custom("build", &["--profile", "boris.json"]);
    let err = partition_error(&engine, &verb).expect("missing fake Boris");
    assert!(
        !err.contains("physically overlap"),
        "target/stage collision decisions belong to Boris, not the CV authority shadow: {err}"
    );
}

#[test]
fn non_profile_derived_stage_roots_are_output_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("content")).unwrap();
    cv_store::workspace_instance::ensure(&root).unwrap();
    let engine = partition_engine(&root, "content");

    let verb = custom(
        "build",
        &[
            "--input",
            "OUTSTRASSE.boris-stage",
            "--html-dir",
            "outstraße",
        ],
    );
    let err = engine.run(&verb, Box::new(|_| {})).unwrap_err().to_string();
    assert!(
        err.contains("derived stage output") && err.contains("workspace content input"),
        "cli stage aliased with effective input must refuse pre-spawn: {err}"
    );

    let verb = custom(
        "build",
        &[
            "--target",
            "a=OUTSTRASSE.boris-stage",
            "--target",
            "z=outstraße",
        ],
    );
    let err = partition_error(&engine, &verb).expect("missing fake Boris");
    assert!(
        !err.contains("physically overlap"),
        "independent target collision decisions belong to Boris, not the CV authority shadow: {err}"
    );
}

#[test]
fn non_profile_cli_theme_layout_rule_and_static_inputs_are_boris_owned() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("content")).unwrap();
    cv_store::workspace_instance::ensure(&root).unwrap();
    let engine = partition_engine(&root, "content");
    for args in [
        vec![
            "--theme",
            "straße-theme",
            "--html-dir",
            "STRASSE-THEME/layouts",
        ],
        vec![
            "--html-layout",
            "cli-theme/layouts/main.html",
            "--html-dir",
            "cli-theme/layouts",
        ],
        vec!["--static-dir", "static-in", "--html-dir", "static-in"],
    ] {
        let verb = custom("build", &args);
        let err = partition_error(&engine, &verb).expect("missing fake Boris");
        assert!(
            !err.contains("layout") && !err.contains("static input tree"),
            "{args:?} reached a CV input-surface shadow refusal: {err}"
        );
    }
}

#[test]
fn derived_theme_siblings_are_not_over_refused_or_shadow_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("content")).unwrap();
    cv_store::workspace_instance::ensure(&root).unwrap();
    let engine = partition_engine(&root, "content");

    let verb = custom(
        "build",
        &[
            "--html-layout",
            "straße-derived/layouts/main.html",
            "--html-dir",
            "straße-derived/out",
        ],
    );
    let err = partition_error(&engine, &verb).expect("missing fake Boris");
    assert!(
        !err.contains("overlaps input authority") && !err.contains("layout"),
        "sibling output inside a derived theme root must not be over-refused: {err}"
    );

    write_custom_profile(
        &root,
        r#"{ "name": "public", "output": "themes/boris/assets", "public": true,
            "theme": "themes/boris" }"#,
    );
    let verb = custom("build", &["--profile", "boris.json"]);
    let err = partition_error(&engine, &verb).expect("missing fake Boris");
    assert!(
        !err.contains("theme assets tree") && !err.contains("theme footer file"),
        "theme input protection belongs to Boris, not a CV shadow: {err}"
    );
}

#[test]
fn html_sitemap_prev_is_output_authority_but_ir_does_not_acquire_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("out.boris-sitemap-prev")).unwrap();
    std::fs::write(
        root.join("out.boris-sitemap-prev/sentinel.txt"),
        "INPUT-SENTINEL
",
    )
    .unwrap();
    cv_store::workspace_instance::ensure(&root).unwrap();
    let engine = partition_engine(&root, "out.boris-sitemap-prev");

    let verb = custom(
        "build",
        &[
            "--html-dir",
            "out",
            "--sitemap",
            "--site-url",
            "https://example.test/docs/",
        ],
    );
    let err = engine.run(&verb, Box::new(|_| {})).unwrap_err().to_string();
    assert!(
        err.contains("derived stage output")
            && err.contains("out.boris-sitemap-prev")
            && err.contains("workspace content input"),
        "the HTML backup sibling must be validated against content authority pre-spawn: {err}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("out.boris-sitemap-prev/sentinel.txt")).unwrap(),
        "INPUT-SENTINEL
"
    );

    write_input_profile(&root, Some("out.boris-sitemap-prev"), "out");
    let verb = custom("build", &["--profile", "boris.json"]);
    let err = engine.run(&verb, Box::new(|_| {})).unwrap_err().to_string();
    assert!(
        err.contains("profile derived stage output") && err.contains("workspace content input"),
        "profile HTML targets validate the same backup sibling pre-spawn: {err}"
    );

    let verb = custom("build", &["--out", "out"]);
    let err = partition_error(&engine, &verb).expect("missing fake Boris");
    assert!(
        !err.contains("boris-sitemap-prev"),
        "IR output must not acquire the HTML-only sitemap backup sibling: {err}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "needs a real pinned boris via CV_BORIS_BIN"]
fn real_boris_stage_input_alias_refuses_before_source_bytes_move() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/corpus-src/happy")
        .canonicalize()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    copy_tree(&fixture, &root);
    let root = root.canonicalize().unwrap();
    write_input_profile(&root, Some("content"), "outstraße");
    let sentinel = root.join("OUTSTRASSE.boris-stage/sentinel.txt");
    std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
    std::fs::write(&sentinel, "STAGE-INPUT-SENTINEL\n").unwrap();
    let engine = ProcessEngine::start(EngineConfig::new(&root)).unwrap();
    let verb = custom(
        "build",
        &[
            "--input",
            "OUTSTRASSE.boris-stage",
            "--profile",
            "boris.json",
        ],
    );
    let err = engine.run(&verb, Box::new(|_| {})).unwrap_err().to_string();
    assert!(
        err.contains("derived stage output") && err.contains("workspace content input"),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(&sentinel).unwrap(),
        "STAGE-INPUT-SENTINEL\n"
    );
}

#[test]
#[ignore = "needs a real pinned boris via CV_BORIS_BIN"]
fn real_boris_derived_theme_sibling_output_builds_and_preserves_boundary() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/corpus-src/happy")
        .canonicalize()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    copy_tree(&fixture, &root);
    copy_tree(&fixture.join("themes/boris"), &root.join("derived-theme"));
    let root = root.canonicalize().unwrap();
    std::fs::write(root.join("derived-theme/footer.html"), "FOOTER-MARKER").unwrap();
    std::fs::write(root.join("derived-theme/arb sibling.txt"), "ARBITRARY").unwrap();
    let engine = ProcessEngine::start(EngineConfig::new(&root)).unwrap();
    let verb = custom(
        "build",
        &[
            "--html-layout",
            "derived-theme/layouts/main.html",
            "--html-dir",
            "derived-theme/out",
        ],
    );
    assert_eq!(engine.run(&verb, Box::new(|_| {})).unwrap(), ExitClass::Ok);
    let html = std::fs::read_to_string(root.join("derived-theme/out/index.html")).unwrap();
    assert!(html.contains("FOOTER-MARKER"));
    assert!(root.join("derived-theme/out/assets/css/boris.css").exists());
    assert!(!root.join("derived-theme/out/arb sibling.txt").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("derived-theme/arb sibling.txt")).unwrap(),
        "ARBITRARY"
    );
}

#[test]
#[ignore = "needs a real pinned boris via CV_BORIS_BIN"]
fn real_boris_sitemap_prev_layout_collision_is_boris_rejected_and_legitimate_rebuild_passes() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/corpus-src/happy")
        .canonicalize()
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    copy_tree(&fixture, &root);
    let root = root.canonicalize().unwrap();
    let collision = root.join("out.boris-sitemap-prev");
    std::fs::copy(root.join("themes/boris/layouts/main.html"), &collision).unwrap();
    let before = std::fs::read(&collision).unwrap();
    let engine = ProcessEngine::start(EngineConfig::new(&root)).unwrap();
    let verb = custom(
        "build",
        &[
            "--html-layout",
            "out.boris-sitemap-prev",
            "--html-dir",
            "out",
            "--sitemap",
            "--site-url",
            "https://example.test/docs/",
        ],
    );
    // The collision reaches pinned Boris rather than a Rust shadow refusal;
    // Boris's own compiler validation is what rejects it.
    assert_eq!(
        engine.run(&verb, Box::new(|_| {})).unwrap(),
        ExitClass::ContentFailure
    );
    assert_eq!(std::fs::read(&collision).unwrap(), before);
    assert!(!root.join("out/index.html").exists());

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    copy_tree(&fixture, &root);
    let root = root.canonicalize().unwrap();
    let engine = ProcessEngine::start(EngineConfig::new(&root)).unwrap();
    let sitemap_build = custom(
        "build",
        &[
            "--html-dir",
            "out",
            "--sitemap",
            "--site-url",
            "https://example.test/docs/",
        ],
    );
    assert_eq!(
        engine.run(&sitemap_build, Box::new(|_| {})).unwrap(),
        ExitClass::Ok
    );
    assert!(root.join("out/sitemap.xml").exists());
    let plain_rebuild = custom("build", &["--html-dir", "out"]);
    assert_eq!(
        engine.run(&plain_rebuild, Box::new(|_| {})).unwrap(),
        ExitClass::Ok
    );
    assert!(!root.join("out/sitemap.xml").exists());
    assert!(!root.join("out.boris-sitemap-prev").exists());
}
