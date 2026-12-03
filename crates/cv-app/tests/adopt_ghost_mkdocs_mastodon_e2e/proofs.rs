use cv_core::engine::BORIS_PIN;
use cv_core::engine::{CancelToken, EngineSource};
use cv_engine::adopt::{self, AdoptError, CollisionKind};
use cv_engine::init::Initializer;
use cv_engine::lab as engine_lab;
use cv_engine::locate::Locator;
use cv_store::imports::{self as store, FinishedExit};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::harness::*;

pub(crate) fn prove_new_workspace_end_to_end(case: &ModeCase, run_id: &str) {
    let (_source_tmp, source_root, record) = workspace_with_run(case, run_id);
    let src = adoption_source(&source_root, &record.run_id, case);

    let (_boris_dir, boris_bin) = fake_boris(true);
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join(format!("{}-site", case.mode));
    let locator = Locator {
        env_override: Some(boris_bin.clone()),
        ..Locator::default()
    };
    let initializer = Initializer::locate(&locator, parent.path(), BORIS_PIN)
        .expect("fake boris initializes workspaces");
    assert_eq!(
        engine_lab::mode(case.mode).unwrap().archetype,
        case.suggested_archetype,
        "the test expectation mirrors the production mode metadata"
    );
    let init_archetype = case.suggested_archetype.unwrap_or("docs");
    let created = initializer
        .create(&target, init_archetype, &CancelToken::new())
        .expect("captured starter initializes");
    assert_eq!(
        created.output.outcome.class(),
        Some(cv_core::engine::ExitClass::Ok)
    );
    let init_argv = std::fs::read_to_string(_boris_dir.path().join("argv.log")).unwrap();
    assert!(
        init_argv
            .lines()
            .any(|line| line.starts_with("init ")
                && line.ends_with(&format!("--type {init_archetype}"))),
        "new-workspace adoption uses the mode's suggested archetype or Boris's docs default:\n{init_argv}"
    );
    let root = created.target;
    let input = cv_app::snapshot::content_input(&root);
    assert_eq!(input, "content");
    let starter = root.join("content/guides/getting-started.md");
    assert!(starter.is_file(), "the captured starter is present");

    let tx = adopt::transact(&root, &src, &input, None, "new", &BTreeMap::new(), 42)
        .expect("new-workspace adoption transacts");
    assert_eq!(tx.written, src.files.len());
    assert_eq!(tx.resumed, 0);
    assert_eq!(
        tx.provenance_copied,
        case.provenance_files.len(),
        "report, manifest, and family provenance evidence is copied"
    );
    assert!(
        !starter.exists(),
        "the starter content tree is replaced inside the journaled transaction"
    );
    assert!(
        root.join("themes/boris/layouts/main.html").is_file(),
        "starter replacement is confined to the content input"
    );

    assert_content_byte_identical(&root, &src, case, &input, None);
    assert_adoption_sidecars(&root, &src, case, &input, "new", None);
    assert_frontmatter_has_no_adoption_provenance(&root, &src, case, &input, None);
    assert_captured_asset_references_are_content_confined(&src, case);
    assert_validate_strictly_precedes_build(&root, &boris_bin, _boris_dir.path(), &input);
}

pub(crate) fn prove_existing_workspace_end_to_end(case: &ModeCase, run_id: &str) {
    let (_source_tmp, workspace, record) = workspace_with_run(case, run_id);
    let src = adoption_source(&workspace, &record.run_id, case);
    let input = cv_app::snapshot::content_input(&workspace);
    assert_eq!(input, "content");
    let existing_ids: BTreeMap<String, String> =
        cv_app::snapshot::workspace_snapshot(&workspace, "dist", None, 0)
            .pages
            .into_iter()
            .map(|page| (page.id, page.path))
            .collect();

    let tx = adopt::transact(
        &workspace,
        &src,
        &input,
        Some("imported"),
        "existing",
        &existing_ids,
        7,
    )
    .expect("existing-workspace merge transacts");
    assert_eq!(tx.written, src.files.len());
    assert_eq!(tx.resumed, 0);
    assert_eq!(
        tx.provenance_copied,
        case.provenance_files.len(),
        "report, manifest, and family provenance evidence is copied"
    );

    assert_content_byte_identical(&workspace, &src, case, &input, Some("imported"));
    assert_adoption_sidecars(&workspace, &src, case, &input, "existing", Some("imported"));
    assert_frontmatter_has_no_adoption_provenance(&workspace, &src, case, &input, Some("imported"));
    assert_captured_asset_references_are_content_confined(&src, case);
    assert!(
        workspace.join("content/index.md").is_file(),
        "the pre-existing workspace page survives outside the merge subfolder"
    );

    let (_boris_dir, boris_bin) = fake_boris(false);
    assert_validate_strictly_precedes_build(&workspace, &boris_bin, _boris_dir.path(), &input);
}

pub(crate) fn prove_path_collision_refuses_before_any_write(case: &ModeCase, run_id: &str) {
    let (_source_tmp, workspace, record) = workspace_with_run(case, run_id);
    let src = adoption_source(&workspace, &record.run_id, case);
    let planned = adopt::plan(&src, "content", Some("imported")).unwrap();
    let victim_display = format!("imported/{}", case.collision_file);
    let victim = planned
        .iter()
        .find(|planned_file| planned_file.display == victim_display)
        .expect("the collision file is part of the plan")
        .clone();
    let victim_path = workspace.join(&victim.target);
    std::fs::create_dir_all(victim_path.parent().unwrap()).unwrap();
    std::fs::write(&victim_path, b"user bytes\n").unwrap();
    drop(cv_store::workspace_mutation::lock_for_content_mutation(&workspace).unwrap());
    let before = tree_state(&workspace);

    let err = adopt::transact(
        &workspace,
        &src,
        "content",
        Some("imported"),
        "existing",
        &BTreeMap::new(),
        7,
    )
    .unwrap_err();
    let AdoptError::Collisions(collisions) = &err else {
        panic!("expected collision refusal, got {err}")
    };
    assert!(
        collisions.iter().any(|collision| {
            collision.kind == CollisionKind::Path && collision.incoming == victim.display
        }),
        "the {} path collision is reported: {collisions:?}",
        case.mode
    );
    assert_eq!(
        tree_state(&workspace),
        before,
        "a path-collision refusal leaves the workspace exactly as it was"
    );
    assert_eq!(
        std::fs::read(&victim_path).unwrap(),
        b"user bytes\n",
        "the colliding user file is never overwritten"
    );
    for planned_file in planned
        .iter()
        .filter(|planned_file| planned_file.target != victim.target)
    {
        assert!(
            !workspace.join(&planned_file.target).exists(),
            "preflight wrote {} before refusing",
            planned_file.target
        );
    }
    assert_no_adoption_sidecar_writes(&workspace, &record.run_id);
}

pub(crate) fn prove_id_collision_refuses_before_any_write(case: &ModeCase, run_id: &str) {
    let (_source_tmp, workspace, record) = workspace_with_run(case, run_id);
    let src = adoption_source(&workspace, &record.run_id, case);
    let page = src
        .pages
        .iter()
        .find(|page| page.entity_id == case.collision_entity)
        .expect("the pinned report names the collision entity");
    let mut existing_ids = BTreeMap::new();
    existing_ids.insert(
        page.entity_id.clone(),
        "elsewhere/pre-existing.md".to_string(),
    );
    drop(cv_store::workspace_mutation::lock_for_content_mutation(&workspace).unwrap());
    let before = tree_state(&workspace);

    let err = adopt::transact(
        &workspace,
        &src,
        "content",
        Some("imported"),
        "existing",
        &existing_ids,
        7,
    )
    .unwrap_err();
    let AdoptError::Collisions(collisions) = &err else {
        panic!("expected collision refusal, got {err}")
    };
    assert!(
        collisions.iter().any(|collision| {
            collision.kind == CollisionKind::Id && collision.incoming == page.entity_id
        }),
        "the {} page-id collision is reported: {collisions:?}",
        case.mode
    );
    assert_eq!(
        tree_state(&workspace),
        before,
        "an id-collision refusal leaves the workspace exactly as it was"
    );
    assert!(
        !workspace.join("content/imported").exists(),
        "no candidate content lands after the id refusal"
    );
    assert_eq!(
        std::fs::read_to_string(workspace.join("content/index.md")).unwrap(),
        "---\nid: home\ntitle: Home\n---\nHome\n",
        "the pre-existing workspace page is untouched"
    );
    assert_no_adoption_sidecar_writes(&workspace, &record.run_id);
}

pub(crate) fn prove_unfinished_run_refuses_adoption_without_writes(case: &ModeCase, run_id: &str) {
    let ws_tmp = tempfile::tempdir().unwrap();
    let workspace = ws_tmp.path().canonicalize().unwrap();
    write(
        &workspace.join("content/index.md"),
        b"---\ntitle: Home\n---\nHome\n",
    );

    let (lab_dir, lab_bin) = fake_lab(case.mode, true);
    let lab = engine_lab::gate(
        EngineSource::EnvOverride,
        &lab_bin,
        &workspace,
        engine_lab::PINNED,
    )
    .expect("fake lab passes the pinned gate");
    let (_input_dir, input) = input_shape();
    let cancel = CancelToken::new();
    let worker = {
        let workspace = workspace.clone();
        let lab = lab.clone();
        let cancel = cancel.clone();
        let input = input.clone();
        let mode = case.mode;
        let input_flag = case.input_flag;
        let run_id = run_id.to_string();
        std::thread::spawn(move || {
            cv_app::migrate::run_lab(
                &workspace,
                &run_id,
                &lab,
                engine_lab::mode(mode).unwrap(),
                vec![(input_flag.into(), input)],
                Vec::new(),
                &cancel,
            )
        })
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if std::fs::read_to_string(lab_dir.path().join("argv.log"))
            .unwrap_or_default()
            .contains(&format!("--mode={}", case.mode))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the held {} lab process never started",
            case.mode
        );
        std::thread::sleep(Duration::from_millis(2));
    }

    let target_tmp = tempfile::tempdir().unwrap();
    let target = target_tmp.path().canonicalize().unwrap();
    write(
        &target.join("content/index.md"),
        b"---\ntitle: Target\n---\nTarget\n",
    );
    drop(cv_store::workspace_mutation::lock_for_content_mutation(&target).unwrap());
    let before = tree_state(&target);
    let err = try_existing_adoption(&workspace, &target, run_id).unwrap_err();
    assert!(
        err.to_string().contains("has not finished successfully"),
        "unfinished run refuses explicitly: {err}"
    );
    assert_eq!(
        tree_state(&target),
        before,
        "an unfinished-run refusal leaves the target workspace exactly as it was"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("content/index.md")).unwrap(),
        "---\ntitle: Target\n---\nTarget\n",
        "the target content is untouched"
    );
    assert!(
        !target.join(store::DIR).exists(),
        "an unfinished-source refusal writes no target import sidecars"
    );

    cancel.cancel();
    let record = join_with_timeout(worker, Duration::from_secs(8), "held import")
        .expect("the cancelled run still records its terminal state");
    assert_eq!(
        record.finished.as_ref().map(|finished| finished.exit),
        Some(FinishedExit::Cancelled),
        "the held lab process is cleaned up as cancellation: {record:?}"
    );
}

pub(crate) fn prove_inventory_run_refuses_adoption_without_writes(case: &ModeCase, run_id: &str) {
    let Some(inventory_mode) = case.inventory_mode else {
        return;
    };
    let ws_tmp = tempfile::tempdir().unwrap();
    let workspace = ws_tmp.path().canonicalize().unwrap();
    write(
        &workspace.join("content/index.md"),
        b"---\ntitle: Home\n---\nHome\n",
    );
    let (_input_dir, input) = input_shape();
    let record =
        completed_capture_record(&workspace, run_id, inventory_mode, case.input_flag, &input);
    assert_inventory_capture_is_family_evidence(&workspace, run_id, case);
    assert_eq!(record.mode, inventory_mode);

    let target_tmp = tempfile::tempdir().unwrap();
    let target = target_tmp.path().canonicalize().unwrap();
    write(
        &target.join("content/index.md"),
        b"---\ntitle: Target\n---\nTarget\n",
    );
    drop(cv_store::workspace_mutation::lock_for_content_mutation(&target).unwrap());
    let before = tree_state(&target);
    let err = try_existing_adoption(&workspace, &target, run_id).unwrap_err();
    assert!(
        err.to_string()
            .contains("is not an exact registered emitting mode"),
        "inventory-only evidence refuses adoption explicitly: {err}"
    );
    assert_eq!(
        tree_state(&target),
        before,
        "an inventory-run refusal leaves the target workspace exactly as it was"
    );
    assert!(
        !target.join(store::DIR).exists(),
        "an inventory-source refusal writes no target import sidecars"
    );
}
