//! Hugo and Jekyll migration adoption proofs over the pinned captured lab
//! runs. Every import is a real `run_lab` process execution whose fake lab
//! replays only manifest-checked capture bytes; adoption and the
//! validate/build gate use the production engine seams.

#![cfg(unix)]

mod common;

use cv_contracts::lab::Report;
use cv_core::engine::BORIS_PIN;
use cv_core::engine::{CancelToken, EngineSource, EventSink, Verb};
use cv_engine::adopt::{self, AdoptError, AdoptionSource, CollisionKind, TxReport};
use cv_engine::init::Initializer;
use cv_engine::lab as engine_lab;
use cv_engine::locate::Locator;
use cv_engine::{EngineConfig, EngineScheduler, ProcessEngine, SeatPolicy};
use cv_store::imports::{self as store, FinishedExit, RunRecord};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LAB_SHIM: &str = include_str!("../../cv-engine/tests/fake-lab/boris-migration-lab");
const BORIS_SHIM: &str = include_str!("../../cv-engine/tests/fake-boris/boris");

struct ModeCase {
    mode: &'static str,
    expected_files: &'static [&'static str],
    media_files: &'static [&'static str],
    expected_provenance: usize,
    collision_asset: &'static str,
    collision_entity: &'static str,
}

const HUGO: ModeCase = ModeCase {
    mode: "hugo",
    expected_files: &[
        "en.md",
        "en/about.md",
        "en/guides.assets/cover.png",
        "en/guides.md",
        "en/guides/inner.md",
        "en/guides/inner/deep-page.md",
        "en/posts.md",
        "en/posts/draft-note.md",
        "en/posts/hello-bundle.assets/banner.png",
        "en/posts/hello-bundle.md",
        "en/posts/markup-shortcode.md",
        "fr.md",
        "fr/posts.md",
        "fr/posts/bonjour.md",
    ],
    media_files: &[
        "en/guides.assets/cover.png",
        "en/posts/hello-bundle.assets/banner.png",
    ],
    expected_provenance: 14,
    collision_asset: "en/posts/hello-bundle.assets/banner.png",
    collision_entity: "en/posts/hello-bundle",
};

const JEKYLL: ModeCase = ModeCase {
    mode: "jekyll",
    expected_files: &[
        "about.md",
        "docs.md",
        "docs/guide-one.md",
        "docs/guide-two.assets/images/hero.png",
        "docs/guide-two.md",
        "index.assets/images/hero.png",
        "index.md",
        "posts.md",
        "posts/draft-notes.md",
        "posts/permalink-post.md",
        "posts/unpublished-post.md",
        "posts/welcome-post.md",
    ],
    media_files: &[
        "docs/guide-two.assets/images/hero.png",
        "index.assets/images/hero.png",
    ],
    expected_provenance: 11,
    collision_asset: "docs/guide-two.assets/images/hero.png",
    collision_entity: "posts/welcome-post",
};

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn slash(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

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
        cv_fixtures::lab::copy_tree(
            &cv_fixtures::fixtures_root().join("captures/init/docs/tree"),
            &dir.path().join("verbs/init/tree"),
        )
        .unwrap();
        write(&dir.path().join("verbs/init/exit-code.txt"), b"0");
        write(
            &dir.path().join("verbs/init/stderr.txt"),
            cv_fixtures::StubEngine::init_report("docs").as_bytes(),
        );
    }
    (dir, bin)
}

fn root_input_shape() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

fn observed_out(out: &Path) -> BTreeMap<String, Vec<u8>> {
    walk_files(out)
        .into_iter()
        .map(|rel| {
            (
                slash(&rel),
                std::fs::read(out.join(&rel)).unwrap_or_else(|e| {
                    panic!("cannot read replayed output {}: {e}", rel.display())
                }),
            )
        })
        .collect()
}

fn assert_run_output_is_the_pinned_capture(ws: &Path, run_id: &str, case: &ModeCase) {
    let observed = observed_out(&store::run_dir(ws, run_id).unwrap().join(store::OUT));
    let captured = cv_fixtures::lab::lab_capture(case.mode).transcript();
    let mut observed_keys: Vec<_> = observed.keys().collect();
    let mut captured_keys: Vec<_> = captured.out.keys().collect();
    observed_keys.sort();
    captured_keys.sort();
    assert_eq!(
        observed_keys, captured_keys,
        "the replayed {} output tree differs from the pinned capture",
        case.mode
    );
    for rel in captured_keys {
        assert_eq!(
            observed[rel], captured.out[rel],
            "replayed {} output {rel} is not byte-identical to the pinned capture",
            case.mode
        );
    }
}

fn completed_run_record(ws: &Path, run_id: &str, case: &ModeCase) -> RunRecord {
    let (_lab_dir, lab_bin) = fake_lab(case.mode, false);
    let lab = engine_lab::gate(EngineSource::EnvOverride, &lab_bin, ws, engine_lab::PINNED)
        .expect("fake lab passes the pinned gate");
    let (_input_dir, root_input) = root_input_shape();
    let record = cv_app::migrate::run_lab(
        ws,
        run_id,
        &lab,
        engine_lab::mode(case.mode).unwrap(),
        vec![("--root".into(), root_input)],
        Vec::new(),
        &CancelToken::new(),
    )
    .expect("run_lab executes");
    assert_eq!(record.mode, case.mode);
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
        vec!["--root"],
        "the record carries the whole-site-tree root input shape"
    );
    let mode_args: Vec<&str> = record
        .argv
        .iter()
        .filter_map(|arg| arg.strip_prefix("--mode="))
        .collect();
    assert_eq!(
        mode_args,
        vec![case.mode],
        "the spawned argv carries exactly one mode selector"
    );
    let captured = cv_fixtures::lab::lab_capture(case.mode).transcript();
    assert_eq!(
        record
            .finished
            .as_ref()
            .and_then(|finished| finished.exit_code),
        Some(captured.exit_code),
        "the process exit code is the pinned capture's"
    );
    let stderr =
        std::fs::read(store::run_dir(ws, run_id).unwrap().join(store::STDERR_LOG)).unwrap();
    assert_eq!(
        stderr,
        captured.stderr.as_bytes(),
        "raw process stderr is the pinned capture's evidence bytes"
    );
    assert_eq!(record.stderr_bytes, Some(stderr.len() as u64));
    assert_eq!(
        record.stderr_sha256,
        Some(store::sha256_hex(&stderr)),
        "the run record authenticates the raw stderr bytes"
    );
    assert_run_output_is_the_pinned_capture(ws, run_id, case);

    let report_bytes = std::fs::read(
        store::run_dir(ws, run_id)
            .unwrap()
            .join(store::OUT)
            .join("report.json"),
    )
    .unwrap();
    let report = Report::decode(&report_bytes).expect("pinned report decodes");
    match (case.mode, &report) {
        ("hugo", Report::Hugo(report)) => {
            assert_eq!(report.pages.len(), 12);
            assert!(
                report
                    .pages
                    .iter()
                    .any(|page| page.language == "fr"
                        && page.output == "content/fr/posts/bonjour.md"),
                "the Hugo capture exercises its multilingual tree"
            );
            let out = store::run_dir(ws, run_id).unwrap().join(store::OUT);
            for rel in ["assets/assets/site-logo.png", "assets/files/notes.txt"] {
                assert!(
                    out.join(rel).is_file(),
                    "the Hugo capture retains non-page-owned static asset evidence at {rel}"
                );
            }
        }
        ("jekyll", Report::Jekyll(report)) => {
            assert_eq!(report.pages.len(), 10);
            assert!(
                report
                    .pages
                    .iter()
                    .any(|page| page.source_path.is_none() && page.output == "content/posts.md"),
                "the Jekyll capture exercises generated collection trunks"
            );
        }
        (mode, report) => panic!("{mode} decoded the wrong report family: {report:?}"),
    }
    record
}

fn workspace_with_run(case: &ModeCase, run_id: &str) -> (tempfile::TempDir, PathBuf, RunRecord) {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    write(
        &ws.join("content/index.md"),
        b"---\nid: home\ntitle: Home\n---\nHome\n",
    );
    let record = completed_run_record(&ws, run_id, case);
    (ws_tmp, ws, record)
}

fn adoption_source(root: &Path, run_id: &str, case: &ModeCase) -> AdoptionSource {
    let src = adopt::source(root, run_id).expect("a real captured run record is adoptable");
    assert_eq!(src.mode, case.mode);
    let actual_files: Vec<&str> = src
        .files
        .iter()
        .map(|file| file.relative.as_str())
        .collect();
    assert_eq!(
        actual_files.as_slice(),
        case.expected_files,
        "the {} candidate tree keeps its whole-site directory and asset layout",
        case.mode
    );
    let markdown: BTreeSet<&str> = case
        .expected_files
        .iter()
        .copied()
        .filter(|relative| relative.ends_with(".md"))
        .collect();
    let report_pages: BTreeSet<&str> = src.pages.iter().map(|page| page.path.as_str()).collect();
    assert_eq!(
        report_pages, markdown,
        "report page rows cover exactly the emitted Markdown tree"
    );
    for media in case.media_files {
        assert!(
            src.files.iter().any(|file| file.relative == *media),
            "the {} capture includes page-owned media {media}",
            case.mode
        );
    }
    src
}

fn landed_base(root: &Path, input: &str, subfolder: Option<&str>) -> PathBuf {
    match subfolder {
        Some(subfolder) => root.join(input).join(subfolder),
        None => root.join(input),
    }
}

fn assert_content_byte_identical(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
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

    let mut landed: Vec<String> = walk_files(&landed_base(root, input, subfolder))
        .iter()
        .map(|relative| slash(relative))
        .collect();
    landed.sort();
    assert_eq!(
        landed.as_slice(),
        case.expected_files,
        "the landed {} tree preserves the captured directory structure exactly",
        case.mode
    );
    for media in case.media_files {
        let source_file = src
            .files
            .iter()
            .find(|file| file.relative == *media)
            .expect("page-owned media is in candidate content");
        let display = match subfolder {
            Some(subfolder) => format!("{subfolder}/{media}"),
            None => media.to_string(),
        };
        assert_eq!(
            std::fs::read(root.join(input).join(display)).unwrap(),
            std::fs::read(&source_file.source).unwrap(),
            "{} media bytes are identical",
            case.mode
        );
    }
}

fn assert_frontmatter_has_no_migration_provenance(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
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
        for line in frontmatter.lines() {
            let key = line
                .split_once(':')
                .map(|(key, _)| key.trim())
                .unwrap_or_default();
            for forbidden in [
                "imported_from",
                "source_format",
                "source_export",
                "source_path",
                "source_root",
                "post_id",
                "post_type",
                "guid",
                "permalink",
                "categories",
                "layout",
                "conversion",
                "provenance",
                "raw_frontmatter",
            ] {
                assert_ne!(
                    key, forbidden,
                    "migration provenance entered Boris frontmatter in {}: {key}\n{frontmatter}",
                    file.relative
                );
            }
            assert!(
                !key.starts_with("x-cv-"),
                "Capture Vector provenance entered Boris frontmatter in {}: {key}",
                file.relative
            );
        }
        let report_format = format!("\"format\": \"boris-{}-migration-lab\"", case.mode);
        for forbidden in [
            report_format.as_str(),
            "\"raw_frontmatter\"",
            "\"dropped_keys\"",
        ] {
            assert!(
                !body.contains(forbidden),
                "lab provenance JSON entered page content in {}: {forbidden}",
                file.relative
            );
        }
    }
}

fn provenance_files(out: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for name in ["report.json", "redirects.json", "provenance_manifest.json"] {
        if out.join(name).is_file() {
            files.push(name.to_string());
        }
    }
    if let Ok(entries) = std::fs::read_dir(out) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with("_manifest.json") && name != "provenance_manifest.json" {
                files.push(name);
            }
        }
    }
    let provenance = out.join("provenance");
    if provenance.is_dir() {
        for relative in walk_files(&provenance) {
            files.push(format!("provenance/{}", slash(&relative)));
        }
    }
    files.sort();
    files.dedup();
    files
}

fn assert_static_site_sidecars(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
    input: &str,
    target_kind: &str,
    subfolder: Option<&str>,
) {
    let run_dir = root.join(store::DIR).join(&src.run_id);
    let expected = provenance_files(&src.out);
    assert_eq!(
        expected.len(),
        case.expected_provenance,
        "the pinned {} capture still carries its expected provenance shape",
        case.mode
    );
    for rel in &expected {
        assert_eq!(
            std::fs::read(run_dir.join(rel)).unwrap(),
            std::fs::read(src.out.join(rel)).unwrap(),
            "{rel} is byte-identical lab provenance under .cv/imports"
        );
    }
    assert_eq!(
        case.mode == "hugo",
        run_dir.join("redirects.json").is_file(),
        "Hugo redirect evidence is copied, and no invented Jekyll redirect file appears"
    );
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
    assert_eq!(record.mode, case.mode);
    assert_eq!(record.target, target_kind);
    assert_eq!(
        record.content_subfolder.as_deref(),
        subfolder,
        "the sidecar records the exact target shape"
    );
    assert_eq!(
        record.inputs, src.record.inputs,
        "the sidecar preserves the validated root-input evidence"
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

    for relative in walk_files(&landed_base(root, input, subfolder)) {
        let file_name = relative
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        for forbidden in [
            "report.json",
            "redirects.json",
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
        "redirects.json",
        "provenance_manifest.json",
        "provenance",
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

fn prove_new_workspace_end_to_end(case: &ModeCase, run_id: &str) {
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
    assert_eq!(
        tx.provenance_copied, case.expected_provenance,
        "report, redirect, and per-page provenance evidence is copied"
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
    assert_static_site_sidecars(&root, &src, case, &input, "new", None);
    assert_frontmatter_has_no_migration_provenance(&root, &src, case, &input, None);
    assert_validate_strictly_precedes_build(&root, &boris_bin, _boris_dir.path(), &input);
}

fn prove_existing_workspace_end_to_end(case: &ModeCase, run_id: &str) {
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
        tx.provenance_copied, case.expected_provenance,
        "report, redirect, and per-page provenance evidence is copied"
    );

    assert_content_byte_identical(&workspace, &src, case, &input, Some("imported"));
    assert_static_site_sidecars(&workspace, &src, case, &input, "existing", Some("imported"));
    assert_frontmatter_has_no_migration_provenance(
        &workspace,
        &src,
        case,
        &input,
        Some("imported"),
    );
    assert!(
        workspace.join("content/index.md").is_file(),
        "the pre-existing workspace page survives outside the merge subfolder"
    );

    let (_boris_dir, boris_bin) = fake_boris(false);
    assert_validate_strictly_precedes_build(&workspace, &boris_bin, _boris_dir.path(), &input);
}

fn prove_path_collision_refuses_before_any_write(case: &ModeCase, run_id: &str) {
    let (_source_tmp, workspace, record) = workspace_with_run(case, run_id);
    let src = adoption_source(&workspace, &record.run_id, case);
    let planned = adopt::plan(&src, "content", Some("imported")).unwrap();
    let victim_display = format!("imported/{}", case.collision_asset);
    let victim = planned
        .iter()
        .find(|planned_file| planned_file.display == victim_display)
        .expect("the page-owned media asset is part of the plan")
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
        "the {} asset path collision is reported: {collisions:?}",
        case.mode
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

fn prove_id_collision_refuses_before_any_write(case: &ModeCase, run_id: &str) {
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

fn prove_unfinished_run_refuses_adoption_without_writes(case: &ModeCase, run_id: &str) {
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
    let (_input_dir, root_input) = root_input_shape();
    let cancel = CancelToken::new();
    let worker = {
        let workspace = workspace.clone();
        let lab = lab.clone();
        let cancel = cancel.clone();
        let root_input = root_input.clone();
        let mode = case.mode;
        let run_id = run_id.to_string();
        std::thread::spawn(move || {
            cv_app::migrate::run_lab(
                &workspace,
                &run_id,
                &lab,
                engine_lab::mode(mode).unwrap(),
                vec![("--root".into(), root_input)],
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

#[test]
fn a_hugo_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&HUGO, "hugo-new-e2e");
}

#[test]
fn a_hugo_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&HUGO, "hugo-existing-e2e");
}

#[test]
fn a_hugo_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&HUGO, "hugo-path-collision");
}

#[test]
fn a_hugo_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&HUGO, "hugo-id-collision");
}

#[test]
fn an_unfinished_hugo_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&HUGO, "hugo-unfinished");
}

#[test]
fn a_jekyll_run_adopts_into_a_new_workspace_end_to_end() {
    prove_new_workspace_end_to_end(&JEKYLL, "jekyll-new-e2e");
}

#[test]
fn a_jekyll_run_merges_into_an_existing_workspace_byte_identically() {
    prove_existing_workspace_end_to_end(&JEKYLL, "jekyll-existing-e2e");
}

#[test]
fn a_jekyll_merge_path_collision_refuses_before_any_write() {
    prove_path_collision_refuses_before_any_write(&JEKYLL, "jekyll-path-collision");
}

#[test]
fn a_jekyll_merge_id_collision_refuses_before_any_write() {
    prove_id_collision_refuses_before_any_write(&JEKYLL, "jekyll-id-collision");
}

#[test]
fn an_unfinished_jekyll_run_refuses_adoption_without_writes() {
    prove_unfinished_run_refuses_adoption_without_writes(&JEKYLL, "jekyll-unfinished");
}
