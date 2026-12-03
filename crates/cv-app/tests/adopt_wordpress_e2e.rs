//! WordPress migration adoption proof over the pinned captured lab run.
//!
//! The import half is a real `run_lab` execution: argv validation,
//! canonicalized input spellings, process spawn, exit classification, and
//! run-record writing. The fake lab process replays only the checked-in
//! pinned capture; no lab JSON or migration output is hand-built. The
//! adoption half is the production crash-aware transaction, followed by
//! the production validate-then-build gate shape.

#![cfg(unix)]

mod common;

use cv_contracts::lab::Document;
use cv_core::engine::BORIS_PIN;
use cv_core::engine::{CancelToken, EngineSource, EventSink, Verb};
use cv_engine::adopt::{self, AdoptError, AdoptionSource, CollisionKind, TxReport};
use cv_engine::init::Initializer;
use cv_engine::lab as engine_lab;
use cv_engine::locate::Locator;
use cv_engine::{EngineConfig, EngineScheduler, ProcessEngine, SeatPolicy};
use cv_store::imports::{self as store, FinishedExit, RunRecord};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LAB_SHIM: &str = include_str!("../../cv-engine/tests/fake-lab/boris-migration-lab");
const BORIS_SHIM: &str = include_str!("../../cv-engine/tests/fake-boris/boris");

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        let ty = entry.file_type().unwrap();
        if ty.is_dir() {
            copy_tree(&entry.path(), &target);
        } else if ty.is_file() {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Every ordinary file below `dir`, relative to `dir`, without following
/// symlinked directories.
fn walk_files(dir: &Path) -> Vec<PathBuf> {
    fn go(base: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
        let absolute = base.join(rel);
        let Ok(entries) = std::fs::read_dir(&absolute) else {
            return;
        };
        for entry in entries.flatten() {
            let next = rel.join(entry.file_name());
            let Ok(ty) = entry.file_type() else {
                continue;
            };
            if ty.is_symlink() {
                out.push(next);
            } else if ty.is_dir() {
                go(base, &next, out);
            } else if ty.is_file() {
                out.push(next);
            }
        }
    }

    let mut out = Vec::new();
    go(dir, Path::new(""), &mut out);
    out.sort();
    out
}

#[derive(Debug, PartialEq, Eq)]
enum TreeEntry {
    Directory,
    File(Vec<u8>),
    Symlink(PathBuf),
}

/// A recursive, byte-bearing view of a test workspace. Refusal tests compare
/// this whole value so "zero-write" cannot be satisfied merely by omitting a
/// few expected artifact names.
fn tree_state(root: &Path) -> Vec<(PathBuf, TreeEntry)> {
    fn go(base: &Path, rel: &Path, out: &mut Vec<(PathBuf, TreeEntry)>) {
        let absolute = base.join(rel);
        let Ok(entries) = std::fs::read_dir(&absolute) else {
            return;
        };
        for entry in entries.flatten() {
            let next = rel.join(entry.file_name());
            let Ok(ty) = entry.file_type() else {
                continue;
            };
            if ty.is_symlink() {
                out.push((
                    next,
                    TreeEntry::Symlink(std::fs::read_link(entry.path()).unwrap_or_default()),
                ));
            } else if ty.is_dir() {
                out.push((next.clone(), TreeEntry::Directory));
                go(base, &next, out);
            } else if ty.is_file() {
                out.push((
                    next,
                    TreeEntry::File(std::fs::read(entry.path()).unwrap_or_default()),
                ));
            }
        }
    }

    let mut out = Vec::new();
    go(root, Path::new(""), &mut out);
    out.sort_by(|left, right| left.0.cmp(&right.0));
    out
}

/// A fake lab binary whose process replays the pinned capture of `mode`.
/// The capture bytes come through `cv_fixtures::lab`, so every replayed
/// file is checked against `fixtures/MANIFEST.toml` before use.
fn fake_lab(mode: &str, hold: bool) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join(engine_lab::exe_name());
    common::install_executable(&bin, LAB_SHIM);
    write(
        &dir.path().join("version.txt"),
        format!("{}\n", engine_lab::PINNED.tool_id).as_bytes(),
    );
    let captured = cv_fixtures::lab::lab_capture(mode).transcript();
    write(&dir.path().join("stdout.txt"), captured.stdout.as_bytes());
    write(&dir.path().join("stderr.txt"), captured.stderr.as_bytes());
    write(
        &dir.path().join("exit-code.txt"),
        captured.exit_code.to_string().as_bytes(),
    );
    for (rel, bytes) in &captured.out {
        write(&dir.path().join("replay").join(rel), bytes);
    }
    if hold {
        write(&dir.path().join("hold"), b"");
    }
    (dir, bin)
}

/// A fake Boris binary gated as the pinned engine. With `with_init`, its
/// `init` verb materializes the captured docs starter rather than a
/// hand-shaped workspace.
fn fake_boris(with_init: bool) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("boris");
    common::install_executable(&bin, BORIS_SHIM);
    let raw =
        std::fs::read_to_string(cv_fixtures::fixtures_root().join("engine-version.txt")).unwrap();
    let build_info = raw
        .lines()
        .find(|line| line.trim_start().starts_with('{'))
        .unwrap()
        .to_string();
    let version: serde_json::Value = serde_json::from_str(&build_info).unwrap();
    write(
        &dir.path().join("version.txt"),
        format!("{}\n", version["version"].as_str().unwrap()).as_bytes(),
    );
    write(&dir.path().join("build-info.txt"), build_info.as_bytes());
    write(&dir.path().join("verbs/validate/exit-code.txt"), b"0");
    write(&dir.path().join("verbs/build/exit-code.txt"), b"0");
    if with_init {
        copy_tree(
            &cv_fixtures::fixtures_root().join("captures/init/docs/tree"),
            &dir.path().join("verbs/init/tree"),
        );
        write(&dir.path().join("verbs/init/exit-code.txt"), b"0");
        write(
            &dir.path().join("verbs/init/stderr.txt"),
            cv_fixtures::StubEngine::init_report("docs").as_bytes(),
        );
    }
    (dir, bin)
}

/// Input paths with the shape the WordPress mode requires. The replaying
/// process never reads them; the pinned capture remains the only migration
/// output authority. They exist so the production adapter performs its real
/// required-file/optional-directory validation and canonicalization.
fn wordpress_input_shape() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let wxr = root.join("export.xml");
    write(&wxr, b"");
    let media = root.join("media");
    std::fs::create_dir_all(&media).unwrap();
    (dir, wxr, media)
}

fn wordpress_record(ws: &Path, run_id: &str) -> RunRecord {
    let (_lab_dir, lab_bin) = fake_lab("wordpress", false);
    let lab = engine_lab::gate(EngineSource::EnvOverride, &lab_bin, ws, engine_lab::PINNED)
        .expect("fake lab passes the pinned gate");
    let (_input_dir, wxr, media) = wordpress_input_shape();
    let record = cv_app::migrate::run_lab(
        ws,
        run_id,
        &lab,
        engine_lab::mode("wordpress").unwrap(),
        vec![("--wxr".into(), wxr), ("--media".into(), media)],
        Vec::new(),
        &CancelToken::new(),
    )
    .expect("run_lab executes");
    assert_eq!(record.mode, "wordpress");
    assert_eq!(record.refused, None, "the run is not refused");
    assert_eq!(
        record.finished.as_ref().map(|finished| finished.exit),
        Some(FinishedExit::Ok),
        "the run finishes ok: {record:?}"
    );
    assert_eq!(
        record
            .inputs
            .iter()
            .map(|input| input.flag.as_str())
            .collect::<Vec<_>>(),
        vec!["--wxr", "--media"],
        "the record carries the WordPress input shape in mode order"
    );
    assert_eq!(
        record
            .argv
            .iter()
            .filter(|arg| arg.starts_with("--mode="))
            .collect::<Vec<_>>(),
        vec!["--mode=wordpress"],
        "the spawned argv carries exactly one WordPress mode selector"
    );
    let report = std::fs::read(
        store::run_dir(ws, run_id)
            .unwrap()
            .join(store::OUT)
            .join("report.json"),
    )
    .unwrap();
    assert!(
        matches!(
            Document::decode("report.json", &report),
            Ok(Document::Report(cv_contracts::lab::Report::WordPress(_)))
        ),
        "the run output is the pinned WordPress report capture"
    );
    record
}

/// An existing workspace holding a real process-produced WordPress run.
fn workspace_with_wordpress_run(run_id: &str) -> (tempfile::TempDir, PathBuf, RunRecord) {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    write(
        &ws.join("content/index.md"),
        b"---\ntitle: Home\n---\nHome\n",
    );
    let record = wordpress_record(&ws, run_id);
    (ws_tmp, ws, record)
}

fn wordpress_source(root: &Path, run_id: &str) -> AdoptionSource {
    let src = adopt::source(root, run_id).expect("a real WordPress run record is adoptable");
    assert_eq!(src.mode, "wordpress");
    assert!(!src.files.is_empty(), "candidate content present");
    assert!(!src.pages.is_empty(), "report pages decoded");
    assert!(
        src.files
            .iter()
            .any(|file| file.relative == "posts/hello-world.assets/2024/01/hero.png"),
        "the capture includes the materialized media asset"
    );
    src
}

fn assert_content_byte_identical(
    root: &Path,
    src: &AdoptionSource,
    input: &str,
    subfolder: Option<&str>,
) {
    let planned = adopt::plan(src, input, subfolder).unwrap();
    assert_eq!(planned.len(), src.files.len());
    for planned_file in &planned {
        assert_eq!(
            std::fs::read(root.join(&planned_file.target)).unwrap(),
            std::fs::read(&planned_file.source).unwrap(),
            "{}",
            planned_file.target
        );
    }

    let manifest_bytes = std::fs::read(src.out.join("media_manifest.json")).unwrap();
    let Document::MediaManifest(manifest) =
        Document::decode("media_manifest.json", &manifest_bytes).unwrap()
    else {
        panic!("wordpress capture has a media manifest")
    };
    let emitted: Vec<&str> = manifest
        .entries
        .iter()
        .filter_map(|entry| entry.emitted_asset_path.as_deref())
        .collect();
    assert_eq!(
        emitted,
        vec!["content/posts/hello-world.assets/2024/01/hero.png"],
        "the pinned capture still proves the media-materialization lane"
    );
    for emitted in emitted {
        let relative = emitted.strip_prefix("content/").unwrap();
        let source_file = src
            .files
            .iter()
            .find(|file| file.relative == relative)
            .expect("the emitted asset is in candidate content");
        let display = match subfolder {
            Some(subfolder) => format!("{subfolder}/{relative}"),
            None => relative.to_string(),
        };
        assert_eq!(
            std::fs::read(root.join(input).join(display)).unwrap(),
            std::fs::read(&source_file.source).unwrap(),
            "media asset bytes are identical"
        );
    }
}

fn assert_frontmatter_has_no_migration_provenance(
    root: &Path,
    src: &AdoptionSource,
    input: &str,
    subfolder: Option<&str>,
) {
    for file in &src.files {
        if !file.relative.ends_with(".md") {
            continue;
        }
        let display = match subfolder {
            Some(subfolder) => format!("{subfolder}/{}", file.relative),
            None => file.relative.clone(),
        };
        let body = std::fs::read_to_string(root.join(input).join(display)).unwrap();
        assert!(
            body.starts_with("---\n"),
            "{} keeps Boris frontmatter",
            file.relative
        );
        let after_open = &body[4..];
        let end = after_open
            .find("\n---")
            .expect("the lab capture closes its frontmatter");
        let frontmatter = &after_open[..end];
        for forbidden in [
            "imported_from",
            "x-cv-",
            "source_format:",
            "source_export:",
            "post_id:",
            "post_type:",
            "guid:",
            "conversion:",
        ] {
            assert!(
                !frontmatter.contains(forbidden),
                "migration provenance entered Boris frontmatter in {}: {forbidden}\n{frontmatter}",
                file.relative
            );
        }
    }
}

fn assert_wordpress_sidecars(
    root: &Path,
    src: &AdoptionSource,
    input: &str,
    target_kind: &str,
    subfolder: Option<&str>,
) {
    let run_dir = root.join(store::DIR).join(&src.run_id);
    for rel in ["report.json", "media_manifest.json"] {
        assert_eq!(
            std::fs::read(run_dir.join(rel)).unwrap(),
            std::fs::read(src.out.join(rel)).unwrap(),
            "{rel} is byte-identical lab provenance under .cv/imports"
        );
    }
    assert!(run_dir.join(store::ADOPTION).is_file());
    assert!(
        !run_dir.join(store::PENDING).exists(),
        "a converged adoption retires its recovery journal"
    );

    let adoptions = store::scan_adoptions(root).unwrap();
    let record = adoptions
        .iter()
        .find(|record| record.run_id == src.run_id)
        .expect("the adoption sidecar is readable");
    assert_eq!(record.mode, "wordpress");
    assert_eq!(record.target, target_kind);
    assert_eq!(
        record.content_subfolder.as_deref(),
        subfolder,
        "the sidecar records the exact target shape"
    );
    assert_eq!(
        record.inputs, src.record.inputs,
        "the sidecar preserves the validated WordPress input evidence"
    );
    assert_eq!(record.pages.len(), src.pages.len());
    for page in &src.pages {
        let want_path = match subfolder {
            Some(subfolder) => format!("{subfolder}/{}", page.path),
            None => page.path.clone(),
        };
        assert!(
            record
                .pages
                .iter()
                .any(|adopted| adopted.entity_id == page.entity_id && adopted.path == want_path),
            "adoption provenance links {} at {want_path}",
            page.entity_id
        );
    }

    let runs = store::scan(root).unwrap();
    let run = runs
        .iter()
        .find_map(|run| {
            run.record
                .as_ref()
                .ok()
                .filter(|record| record.run_id == src.run_id)
        })
        .expect("the target run record is readable");
    assert!(run.adopted.is_some(), "the run is marked adopted");

    // Adoption writes no lab report or manifest into the content input.
    // WordPress's captured content itself contains lab-authored HTML
    // comments; those bytes are candidate content and are covered by the
    // byte-identity assertion rather than treated as Capture Vector
    // provenance writes. Scan the landed tree rather than the plan: an
    // implementation that wrongly copied extra provenance into content
    // would not appear in the plan.
    for relative in walk_files(&root.join(input)) {
        let file_name = relative
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        for forbidden in [
            "report.json",
            "media_manifest.json",
            "provenance_manifest.json",
            store::ADOPTION,
            store::PENDING,
        ] {
            assert_ne!(
                file_name,
                forbidden,
                "provenance file {forbidden} landed in content at {}",
                relative.display()
            );
        }
        assert!(
            !relative
                .components()
                .any(|component| component.as_os_str() == "provenance"),
            "a provenance tree landed in content at {}",
            relative.display()
        );
    }
}

fn assert_validate_strictly_precedes_build(
    root: &Path,
    boris: &Path,
    boris_home: &Path,
    input: &str,
) {
    let mut config = EngineConfig::new(root);
    let mut locator = Locator::from_env(root);
    locator.env_override = Some(boris.to_path_buf());
    config.locator = locator;
    config.content_input = input.into();
    let engine = ProcessEngine::start(config).expect("fake boris passes the pinned gate");
    let scheduler = EngineScheduler::new(std::sync::Arc::new(engine), SeatPolicy::StopWatch);
    let argv_log = boris_home.join("argv.log");
    let before = std::fs::read_to_string(&argv_log)
        .unwrap_or_default()
        .lines()
        .count();

    let cancel = CancelToken::new();
    let run = |verb: Verb, sink: EventSink| {
        scheduler
            .run_reported(&verb, sink, &cancel)
            .map(|report| report.exit)
    };
    let sink = || Box::new(|_: cv_core::events::Envelope| {}) as EventSink;
    let (validate, build) =
        adopt::validate_then_build_with_input(&run, &sink, Some(input)).expect("gate runs");
    assert_eq!(validate, cv_core::engine::ExitClass::Ok);
    assert_eq!(build, Some(cv_core::engine::ExitClass::Ok));

    let argv = std::fs::read_to_string(&argv_log).unwrap();
    let lines: Vec<&str> = argv.lines().skip(before).collect();
    let validate_at = lines
        .iter()
        .position(|line| line.starts_with("validate"))
        .expect("validate ran");
    let build_at = lines
        .iter()
        .position(|line| line.starts_with("build"))
        .expect("build ran");
    assert_eq!(lines[validate_at], format!("validate --input {input}"));
    assert_eq!(lines[build_at], format!("build --input {input}"));
    assert!(
        validate_at < build_at,
        "validate strictly before build:\n{}",
        lines.join("\n")
    );
}

fn assert_no_adoption_sidecar_writes(root: &Path, run_id: &str) {
    let run_dir = root.join(store::DIR).join(run_id);
    for rel in [
        store::PENDING,
        store::ADOPTION,
        "report.json",
        "media_manifest.json",
    ] {
        assert!(
            !run_dir.join(rel).exists(),
            "zero-write refusal left {rel} at {}",
            run_dir.display()
        );
    }
}

fn try_existing_adoption(
    source_root: &Path,
    target_root: &Path,
    run_id: &str,
) -> Result<TxReport, AdoptError> {
    // This is the production ordering at the engine seam: decode and gate
    // the run first; only an adoptable source may open a target transaction.
    let src = adopt::source(source_root, run_id)?;
    adopt::transact(
        target_root,
        &src,
        "content",
        Some("imported"),
        "existing",
        &BTreeMap::new(),
        7,
    )
}

fn join_with_timeout<T: Send + 'static>(
    handle: std::thread::JoinHandle<T>,
    timeout: Duration,
    what: &str,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(handle.join());
    });
    rx.recv_timeout(timeout)
        .unwrap_or_else(|_| panic!("{what} did not finish within {timeout:?}"))
        .unwrap_or_else(|_| panic!("{what} panicked"))
}

#[test]
fn a_wordpress_run_adopts_into_a_new_workspace_end_to_end() {
    let (_source_tmp, source_root, record) = workspace_with_wordpress_run("wp-new-e2e");
    let src = wordpress_source(&source_root, &record.run_id);

    let (_boris_dir, boris_bin) = fake_boris(true);
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("wordpress-site");
    let locator = Locator {
        env_override: Some(boris_bin.clone()),
        ..Locator::default()
    };
    let initializer = Initializer::locate(&locator, parent.path(), BORIS_PIN)
        .expect("fake boris initializes workspaces");
    let created = initializer
        .create(&target, "docs", &CancelToken::new())
        .expect("captured starter initializes");
    assert_eq!(
        created.output.outcome.class(),
        Some(cv_core::engine::ExitClass::Ok)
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
    assert!(
        !starter.exists(),
        "the starter content tree is replaced inside the journaled transaction"
    );
    assert!(
        root.join("themes/boris/layouts/main.html").is_file(),
        "starter replacement is confined to the content input"
    );

    assert_content_byte_identical(&root, &src, &input, None);
    assert_wordpress_sidecars(&root, &src, &input, "new", None);
    assert_frontmatter_has_no_migration_provenance(&root, &src, &input, None);
    assert_validate_strictly_precedes_build(&root, &boris_bin, _boris_dir.path(), &input);
}

#[test]
fn a_wordpress_run_merges_into_an_existing_workspace_byte_identically() {
    let (_source_tmp, workspace, record) = workspace_with_wordpress_run("wp-existing-e2e");
    let src = wordpress_source(&workspace, &record.run_id);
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
        tx.provenance_copied, 2,
        "WordPress provenance is report.json plus media_manifest.json in the pinned capture"
    );

    assert_content_byte_identical(&workspace, &src, &input, Some("imported"));
    assert_wordpress_sidecars(&workspace, &src, &input, "existing", Some("imported"));
    assert_frontmatter_has_no_migration_provenance(&workspace, &src, &input, Some("imported"));
    assert!(
        workspace.join("content/index.md").is_file(),
        "the pre-existing workspace page survives outside the merge subfolder"
    );

    let (_boris_dir, boris_bin) = fake_boris(false);
    assert_validate_strictly_precedes_build(&workspace, &boris_bin, _boris_dir.path(), &input);
}

#[test]
fn a_wordpress_merge_path_collision_refuses_before_any_write() {
    let (_source_tmp, workspace, record) = workspace_with_wordpress_run("wp-path-collision");
    let src = wordpress_source(&workspace, &record.run_id);
    let planned = adopt::plan(&src, "content", Some("imported")).unwrap();
    let victim = planned
        .iter()
        .find(|planned_file| {
            planned_file.display == "imported/posts/hello-world.assets/2024/01/hero.png"
        })
        .expect("the media asset is part of the plan")
        .clone();
    let victim_path = workspace.join(&victim.target);
    std::fs::create_dir_all(victim_path.parent().unwrap()).unwrap();
    std::fs::write(&victim_path, b"user media bytes\n").unwrap();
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
        "the WordPress asset path collision is reported: {collisions:?}"
    );
    assert_eq!(
        tree_state(&workspace),
        before,
        "a path-collision refusal leaves the workspace exactly as it was"
    );
    assert_eq!(
        std::fs::read(&victim_path).unwrap(),
        b"user media bytes\n",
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

#[test]
fn a_wordpress_merge_id_collision_refuses_before_any_write() {
    let (_source_tmp, workspace, record) = workspace_with_wordpress_run("wp-id-collision");
    let src = wordpress_source(&workspace, &record.run_id);
    let page = src
        .pages
        .iter()
        .find(|page| page.entity_id == "posts/hello-world")
        .expect("the pinned WordPress report names the hello-world post");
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
        "the WordPress page-id collision is reported: {collisions:?}"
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
        "---\ntitle: Home\n---\nHome\n",
        "the pre-existing workspace page is untouched"
    );
    assert_no_adoption_sidecar_writes(&workspace, &record.run_id);
}

#[test]
fn an_unfinished_wordpress_run_refuses_adoption_without_writes() {
    let ws_tmp = tempfile::tempdir().unwrap();
    let workspace = ws_tmp.path().canonicalize().unwrap();
    write(
        &workspace.join("content/index.md"),
        b"---\ntitle: Home\n---\nHome\n",
    );
    let run_id = "wp-unfinished";

    let (lab_dir, lab_bin) = fake_lab("wordpress", true);
    let lab = engine_lab::gate(
        EngineSource::EnvOverride,
        &lab_bin,
        &workspace,
        engine_lab::PINNED,
    )
    .expect("fake lab passes the pinned gate");
    let (_input_dir, wxr, media) = wordpress_input_shape();
    let cancel = CancelToken::new();
    let worker = {
        let workspace = workspace.clone();
        let lab = lab.clone();
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            cv_app::migrate::run_lab(
                &workspace,
                run_id,
                &lab,
                engine_lab::mode("wordpress").unwrap(),
                vec![("--wxr".into(), wxr), ("--media".into(), media)],
                Vec::new(),
                &cancel,
            )
        })
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if std::fs::read_to_string(lab_dir.path().join("argv.log"))
            .unwrap_or_default()
            .contains("--mode=wordpress")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the held WordPress lab process never started"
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
    let record = join_with_timeout(worker, Duration::from_secs(8), "held WordPress import")
        .expect("the cancelled run still records its terminal state");
    assert_eq!(
        record.finished.as_ref().map(|finished| finished.exit),
        Some(FinishedExit::Cancelled),
        "the held lab process is cleaned up as cancellation: {record:?}"
    );
}
