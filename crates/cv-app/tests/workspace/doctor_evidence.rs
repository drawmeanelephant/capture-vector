use super::*;

#[cfg(unix)]
#[test]
fn a_located_lab_is_disclosed_with_its_source_and_matching_pin() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let lab = FakeLab::new(cv_engine::lab::PINNED.tool_id);
    let mut env = absent_env(cfg.path());
    env.lab_locator = Some(lab.locator());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let status = doctor_row(&wb, "lab", "lab.status");
    assert_eq!(status.title, cv_engine::lab::PINNED.tool_id);
    assert_eq!(status.detail, "CV_MIGRATION_LAB_BIN");
    assert_eq!(status.badge.as_ref().map(|c| c.text.as_str()), Some("OK"));
    assert_eq!(
        doctor_row(&wb, "lab", "lab.path").title,
        lab.bin.display().to_string()
    );
    assert_eq!(
        doctor_row(&wb, "lab", "lab.pin")
            .badge
            .as_ref()
            .map(|c| c.text.as_str()),
        Some("match")
    );
}

#[cfg(unix)]
#[test]
fn a_lab_pin_mismatch_is_disclosed_without_falling_through() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let lab = FakeLab::new("boris-migration-lab/0.8.0");
    let mut env = absent_env(cfg.path());
    env.lab_locator = Some(lab.locator());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let status = doctor_row(&wb, "lab", "lab.status");
    assert_eq!(status.title, "boris-migration-lab/0.8.0");
    assert_eq!(
        status.detail,
        format!("pinned {}", cv_engine::lab::PINNED.tool_id)
    );
    assert_eq!(
        doctor_row(&wb, "lab", "lab.pin")
            .badge
            .as_ref()
            .map(|c| c.text.as_str()),
        Some("differs")
    );
    assert_eq!(
        doctor_row(&wb, "lab", "lab.source").detail,
        "CV_MIGRATION_LAB_BIN"
    );

    wb.run_command(cv_model::modules::doctor::COPY_BUNDLE);
    let [ShellRequest::Copy(text)] = wb.requests.as_slice() else {
        panic!("expected one copied support bundle");
    };
    let bundle: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(bundle["lab"]["source"], "CV_MIGRATION_LAB_BIN");
}

#[test]
fn an_absent_lab_is_disclosed_with_the_injected_search_count() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    let mut env = absent_env(cfg.path());
    env.lab_locator = Some(Locator {
        path_var: Some(std::env::join_paths([empty.path()]).unwrap()),
        ..Locator::default()
    });
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let status = doctor_row(&wb, "lab", "lab.status");
    assert_eq!(status.title, "boris-migration-lab not found");
    assert_eq!(status.detail, "1 searched");
}

#[test]
fn an_absent_content_audit_is_disclosed_with_the_injected_search_count() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    let mut env = absent_env(cfg.path());
    env.content_audit_locator = Some(Locator {
        path_var: Some(std::env::join_paths([empty.path()]).unwrap()),
        ..Locator::default()
    });
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let status = doctor_row(&wb, "content-audit", "content-audit.status");
    assert_eq!(status.title, "boris-content-audit not found");
    assert_eq!(status.detail, "1 searched");
    assert_eq!(
        doctor_row(&wb, "content-audit", "content-audit.workspace").detail,
        "content"
    );
}

#[test]
fn malformed_content_audit_evidence_is_counted_without_rewriting_it() {
    let ws = workspace("happy");
    let evidence = ws.path().join(".cv/content-audit");
    std::fs::create_dir_all(evidence.join("run-1")).unwrap();
    std::fs::write(
        evidence.join("schema.json"),
        r#"{"format":"cv-sidecar","namespace":"content-audit","schema_version":1}"#,
    )
    .unwrap();
    std::fs::write(evidence.join("run-1/run.json"), b"not json").unwrap();
    let before = std::fs::read(evidence.join("run-1/run.json")).unwrap();

    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let ns = doctor_row(&wb, "store", "store.ns.content-audit");
    assert_eq!(ns.detail, "schema v1");
    let runs = doctor_row(&wb, "content-audit", "content-audit.evidence.runs");
    assert_eq!(runs.detail, "1 run");
    assert_eq!(
        runs.badge.as_ref().map(|c| c.text.as_str()),
        Some("degraded")
    );
    assert_eq!(
        std::fs::read(evidence.join("run-1/run.json")).unwrap(),
        before
    );

    wb.run_command(cv_model::modules::doctor::COPY_BUNDLE);
    let requests = std::mem::take(&mut wb.requests);
    let [ShellRequest::Copy(text)] = requests.as_slice() else {
        panic!("expected one copied support bundle, got {requests:?}");
    };
    let bundle: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(bundle["contentAudit"]["evidence"]["runs"], 1);
    assert_eq!(bundle["contentAudit"]["evidence"]["unreadableRuns"], 1);
    assert_eq!(bundle["contentAudit"]["contentRoot"], "content");
    assert!(!text.contains(ws.path().to_str().unwrap()), "{text}");
}

#[test]
fn a_fresh_imports_namespace_is_disclosed_without_creating_it() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let ns = doctor_row(&wb, "store", "store.ns.imports");
    assert_eq!(ns.title, ".cv/imports");
    assert_eq!(ns.detail, "not stamped");
    assert_eq!(
        doctor_row(&wb, "store", "store.imports.runs").detail,
        "none"
    );
    assert_eq!(
        doctor_row(&wb, "store", "store.imports.review").detail,
        "no decisions"
    );
    assert!(
        !ws.path().join(".cv/imports").exists(),
        "Doctor/store inspection must not create the imports namespace"
    );
}

#[test]
fn degraded_imports_evidence_is_counted_without_rewriting_it() {
    let ws = workspace("happy");
    let imports = ws.path().join(".cv/imports");
    std::fs::create_dir_all(imports.join("run-1")).unwrap();
    std::fs::write(
        imports.join("schema.json"),
        r#"{"format":"cv-sidecar","namespace":"imports","schema_version":1}"#,
    )
    .unwrap();
    std::fs::write(imports.join("run-1/run.json"), b"not json").unwrap();
    std::fs::write(imports.join("review.jsonl"), b"not json\n").unwrap();
    let before_run = std::fs::read(imports.join("run-1/run.json")).unwrap();
    let before_review = std::fs::read(imports.join("review.jsonl")).unwrap();

    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let ns = doctor_row(&wb, "store", "store.ns.imports");
    assert_eq!(ns.detail, "schema v1");
    let runs = doctor_row(&wb, "store", "store.imports.runs");
    assert_eq!(runs.detail, "1 run");
    assert_eq!(
        runs.badge.as_ref().map(|c| c.text.as_str()),
        Some("degraded")
    );
    let review = doctor_row(&wb, "store", "store.imports.review");
    assert_eq!(review.detail, "1 line");
    assert_eq!(
        review.badge.as_ref().map(|c| c.text.as_str()),
        Some("degraded")
    );
    assert_eq!(
        std::fs::read(imports.join("run-1/run.json")).unwrap(),
        before_run
    );
    assert_eq!(
        std::fs::read(imports.join("review.jsonl")).unwrap(),
        before_review
    );
}

#[test]
fn doctor_open_and_bundle_copy_refresh_imports_health_from_disk() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);
    assert_eq!(
        doctor_row(&wb, "store", "store.imports.runs").detail,
        "none"
    );

    let imports = ws.path().join(".cv/imports");
    std::fs::create_dir_all(imports.join("run-1")).unwrap();
    std::fs::write(imports.join("run-1/run.json"), b"not json").unwrap();
    wb.run_command("shell.doctor");
    assert_eq!(
        doctor_row(&wb, "store", "store.imports.runs").detail,
        "1 run"
    );

    std::fs::create_dir_all(imports.join("run-2")).unwrap();
    std::fs::write(imports.join("run-2/run.json"), b"not json").unwrap();
    wb.run_command(cv_model::modules::doctor::COPY_BUNDLE);
    let requests = std::mem::take(&mut wb.requests);
    let [ShellRequest::Copy(text)] = requests.as_slice() else {
        panic!("expected one copied support bundle, got {requests:?}");
    };
    let bundle: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(bundle["store"]["imports"]["runs"], 2);
}

#[test]
fn a_review_decision_mutation_refreshes_doctor_imports_health() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);
    assert_eq!(
        doctor_row(&wb, "store", "store.imports.review").detail,
        "no decisions"
    );

    let mut port = cv_app::migrate::DiskPort::open(
        ws.path(),
        cv_model::modules::migrate::LabState::NoWorkspace,
    );
    cv_model::modules::migrate::MigratePort::record(
        &mut port,
        "run-1",
        "item-1",
        cv_model::modules::migrate::ReviewState::Deferred,
    )
    .unwrap();

    assert_eq!(
        doctor_row(&wb, "store", "store.imports.review").detail,
        "1 line"
    );
}

#[cfg(unix)]
#[test]
fn a_finished_import_worker_refreshes_doctor_imports_health() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);
    assert_eq!(
        doctor_row(&wb, "store", "store.imports.runs").detail,
        "none"
    );

    let source = ws.path().join("hugo-source");
    std::fs::create_dir_all(source.join("content")).unwrap();
    let lab = FakeLab::new(cv_engine::lab::PINNED.tool_id);
    let identity = cv_engine::lab::gate(
        cv_core::engine::EngineSource::EnvOverride,
        &lab.bin,
        ws.path(),
        cv_engine::lab::PINNED,
    )
    .unwrap();
    let job = cv_model::command::ImportJob {
        workspace: ws.path().to_path_buf(),
        run_id: "refresh-health".into(),
        mode: "hugo-inventory".into(),
        phase: cv_model::command::ImportPhase::Inventory,
        inputs: vec![("--root".into(), source)],
        extras: Vec::new(),
        cancel: cv_core::engine::CancelToken::new(),
        operation: cv_model::status::StatusOperation::mint(),
    };
    cv_app::migrate::spawn_import_with(&mut wb, job, Some(identity))
        .expect("import worker spawned")
        .join()
        .unwrap();
    wb.drain();

    assert_eq!(
        cv_model::modules::doctor::installed()
            .get()
            .store
            .imports
            .and_then(|h| h.runs),
        Some(1)
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_imports_schema_stamp_is_unreadable_not_trusted() {
    let ws = workspace("happy");
    let imports = ws.path().join(".cv/imports");
    std::fs::create_dir_all(&imports).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let planted = outside.path().join("schema.json");
    std::fs::write(
        &planted,
        r#"{"format":"cv-sidecar","namespace":"imports","schema_version":1}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(&planted, imports.join("schema.json")).unwrap();

    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let ns = doctor_row(&wb, "store", "store.ns.imports");
    assert_ne!(ns.detail, "schema v1");
    assert!(
        ns.detail.contains("symlink") || ns.badge.as_ref().is_some_and(|c| c.text == "unreadable"),
        "symlinked schema stamp was trusted or hidden: {ns:?}"
    );
}

#[test]
fn a_successful_research_capture_reveals_the_new_inbox_note() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let env = absent_env(cfg.path());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);
    wb.run_command("shell.goto.pages");
    capture(&mut wb, "Reveal me");
    assert_eq!(wb.registry.get(wb.active).unwrap().spec().id, "research");
    assert_eq!(wb.active_nav(), Some("inbox"));
    let key = wb.selected_key().expect("the captured note is selected");
    assert!(key.starts_with("note-"), "{key}");
    assert_eq!(module_len(&wb, "research", Some("inbox")), 1);
}

#[test]
fn degraded_research_note_follows_the_oliver_evidence_in_doctor() {
    let ws = workspace("happy");
    let cfg = tempfile::tempdir().unwrap();
    let mut env = absent_env(cfg.path());
    env.oliver_locator = Some(Locator::default());
    let mut wb = init();
    open(&mut wb, ws.path(), &env);

    let status = doctor_row(&wb, "research", "research.oliver.status");
    assert_eq!(status.title, "Oliver not found", "{status:?}");
    let pin = doctor_row(&wb, "research", "research.oliver.pin");
    assert!(pin.detail.contains("oliver 1.3.0"), "{pin:?}");

    capture(&mut wb, "# Source is still readable");
    wb.follow_link();
    assert_eq!(wb.registry.get(wb.active).unwrap().spec().id, "doctor");
    assert_eq!(wb.active_nav(), Some("research"));
    assert_eq!(wb.selected_key(), Some("research.oliver.status"));
    wb.run_command(cv_model::modules::doctor::COPY_OLIVER_RECOVERY);
    assert!(
        wb.requests.iter().any(|r| matches!(
            r,
            ShellRequest::Copy(text)
                if text == cv_model::modules::doctor::OLIVER_RECOVERY_COMMAND
        )),
        "{:?}",
        wb.requests
    );
}
