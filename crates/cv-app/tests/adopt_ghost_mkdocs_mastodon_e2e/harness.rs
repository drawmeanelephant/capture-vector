use crate::common;
use cv_contracts::lab::{Inventory, Report};
use cv_core::engine::{CancelToken, EngineSource, EventSink, Verb};
use cv_engine::adopt::{self, AdoptError, AdoptionSource, TxReport};
use cv_engine::lab as engine_lab;
use cv_engine::locate::Locator;
use cv_engine::{EngineConfig, EngineScheduler, ProcessEngine, SeatPolicy};
use cv_store::imports::{self as store, FinishedExit, RunRecord};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

const LAB_SHIM: &str = include_str!("../../../cv-engine/tests/fake-lab/boris-migration-lab");
const BORIS_SHIM: &str = include_str!("../../../cv-engine/tests/fake-boris/boris");

pub(crate) struct ModeCase {
    pub(crate) mode: &'static str,
    pub(crate) input_flag: &'static str,
    pub(crate) inventory_mode: Option<&'static str>,
    pub(crate) suggested_archetype: Option<&'static str>,
    pub(crate) expected_files: &'static [&'static str],
    pub(crate) unreported_markdown: &'static [&'static str],
    pub(crate) non_page_markdown: &'static [&'static str],
    pub(crate) media_files: &'static [&'static str],
    pub(crate) provenance_files: &'static [&'static str],
    pub(crate) collision_file: &'static str,
    pub(crate) collision_entity: &'static str,
}

pub(crate) const GHOST: ModeCase = ModeCase {
    mode: "ghost",
    input_flag: "--root",
    inventory_mode: Some("ghost-inventory"),
    suggested_archetype: Some("blog"),
    expected_files: &[
        "pages.md",
        "pages/about.md",
        "posts.md",
        "posts/draft-notes.md",
        "posts/lexical-dispatch.assets/2024/02/gallery-1.png",
        "posts/lexical-dispatch.assets/2024/02/gallery-2.png",
        "posts/lexical-dispatch.md",
        "posts/mobiledoc-legacy.md",
        "posts/scheduled-release.md",
        "posts/welcome-post.assets/2024/01/hero.png",
        "posts/welcome-post.md",
    ],
    unreported_markdown: &["pages.md", "posts.md"],
    non_page_markdown: &[],
    media_files: &[
        "posts/lexical-dispatch.assets/2024/02/gallery-1.png",
        "posts/lexical-dispatch.assets/2024/02/gallery-2.png",
        "posts/welcome-post.assets/2024/01/hero.png",
    ],
    provenance_files: &["provenance_manifest.json", "report.json"],
    collision_file: "posts/welcome-post.assets/2024/01/hero.png",
    collision_entity: "posts/welcome-post",
};

pub(crate) const MKDOCS: ModeCase = ModeCase {
    mode: "mkdocs",
    input_flag: "--root",
    inventory_mode: Some("mkdocs-inventory"),
    suggested_archetype: Some("docs"),
    expected_files: &[
        "about.md",
        "guide/advanced/deep.md",
        "guide/index.md",
        "guide/setup.md",
        "includes/snippets/shared.md",
        "index.assets/img/hero.png",
        "index.md",
        "orphan.md",
        "reference/api.md",
        "reference/index.md",
    ],
    unreported_markdown: &["includes/snippets/shared.md"],
    non_page_markdown: &["includes/snippets/shared.md"],
    media_files: &["index.assets/img/hero.png"],
    provenance_files: &["provenance_manifest.json", "report.json"],
    collision_file: "index.assets/img/hero.png",
    collision_entity: "reference/api",
};

pub(crate) const MASTODON: ModeCase = ModeCase {
    mode: "mastodon",
    input_flag: "--root",
    inventory_mode: Some("mastodon-inventory"),
    suggested_archetype: None,
    expected_files: &[
        "mastodon/1001.assets/emoji/emoji_star.png",
        "mastodon/1001.md",
        "mastodon/1004.assets/photo1.png",
        "mastodon/1004.md",
        "mastodon/1005.md",
        "mastodon/1006.md",
        "mastodon/1007.md",
        "mastodon/1008.md",
        "mastodon/1009.md",
        "mastodon/1010.md",
        "mastodon/1012.md",
    ],
    unreported_markdown: &[],
    non_page_markdown: &[],
    media_files: &[
        "mastodon/1001.assets/emoji/emoji_star.png",
        "mastodon/1004.assets/photo1.png",
    ],
    provenance_files: &["provenance_manifest.json", "report.json"],
    collision_file: "mastodon/1004.assets/photo1.png",
    collision_entity: "mastodon/1008",
};

pub(crate) fn write(path: &Path, bytes: &[u8]) {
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
pub(crate) enum TreeEntry {
    Directory,
    File(Vec<u8>),
    Symlink(PathBuf),
}

pub(crate) fn tree_state(root: &Path) -> Vec<(PathBuf, TreeEntry)> {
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

pub(crate) fn fake_lab(mode: &str, hold: bool) -> (tempfile::TempDir, PathBuf) {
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

pub(crate) fn fake_boris(with_init: bool) -> (tempfile::TempDir, PathBuf) {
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

pub(crate) fn input_shape() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("source");
    std::fs::create_dir_all(&input).unwrap();
    let input = input.canonicalize().unwrap();
    (dir, input)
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

fn assert_run_output_is_the_pinned_capture(ws: &Path, run_id: &str, mode: &str) {
    let observed = observed_out(&store::run_dir(ws, run_id).unwrap().join(store::OUT));
    let captured = cv_fixtures::lab::lab_capture(mode).transcript();
    let mut observed_keys: Vec<_> = observed.keys().collect();
    let mut captured_keys: Vec<_> = captured.out.keys().collect();
    observed_keys.sort();
    captured_keys.sort();
    assert_eq!(
        observed_keys, captured_keys,
        "the replayed {mode} output tree differs from the pinned capture"
    );
    for rel in captured_keys {
        assert_eq!(
            observed[rel], captured.out[rel],
            "replayed {mode} output {rel} is not byte-identical to the pinned capture"
        );
    }
}

pub(crate) fn completed_capture_record(
    ws: &Path,
    run_id: &str,
    mode: &str,
    input_flag: &str,
    input: &Path,
) -> RunRecord {
    let (_lab_dir, lab_bin) = fake_lab(mode, false);
    let lab = engine_lab::gate(EngineSource::EnvOverride, &lab_bin, ws, engine_lab::PINNED)
        .expect("fake lab passes the pinned gate");
    let record = cv_app::migrate::run_lab(
        ws,
        run_id,
        &lab,
        engine_lab::mode(mode).unwrap(),
        vec![(input_flag.into(), input.to_path_buf())],
        Vec::new(),
        &CancelToken::new(),
    )
    .expect("run_lab executes");
    assert_eq!(record.mode, mode);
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
        vec![input_flag],
        "the record carries the mode's input flag shape"
    );
    assert_eq!(
        record.inputs[0].path,
        input.display().to_string(),
        "the record preserves the canonical input evidence"
    );
    let mode_args: Vec<&str> = record
        .argv
        .iter()
        .filter_map(|arg| arg.strip_prefix("--mode="))
        .collect();
    assert_eq!(
        mode_args,
        vec![mode],
        "the spawned argv carries exactly one mode selector"
    );
    let input_args: Vec<&str> = record
        .argv
        .iter()
        .filter_map(|arg| {
            arg.strip_prefix(input_flag)
                .and_then(|rest| rest.strip_prefix('='))
        })
        .collect();
    assert_eq!(
        input_args,
        vec![input.to_string_lossy().as_ref()],
        "the spawned argv carries exactly one input path"
    );
    let captured = cv_fixtures::lab::lab_capture(mode).transcript();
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
    assert_run_output_is_the_pinned_capture(ws, run_id, mode);
    record
}

pub(crate) fn assert_inventory_capture_is_family_evidence(
    ws: &Path,
    run_id: &str,
    case: &ModeCase,
) {
    let out = store::run_dir(ws, run_id).unwrap().join(store::OUT);
    assert!(
        !out.join("content").exists(),
        "the {} inventory capture emits no candidate content tree",
        case.mode
    );
    assert!(
        !out.join("report.json").exists(),
        "the {} inventory capture is not an emit report",
        case.mode
    );
    let bytes = std::fs::read(out.join("inventory.json")).unwrap();
    match (
        case.mode,
        Inventory::decode(&bytes).expect("inventory decodes"),
    ) {
        ("ghost", Inventory::Ghost(inventory)) => {
            assert_eq!(inventory.mode, "inventory");
            assert!(
                inventory
                    .source
                    .path
                    .ends_with("/src/mini-ghost/ghost-export.json"),
                "the Ghost inventory reads the pinned export JSON"
            );
            assert_eq!(inventory.posts.len(), 6);
            assert_eq!(
                inventory
                    .posts
                    .iter()
                    .filter(|post| post.feature_image.is_some())
                    .count(),
                1,
                "the Ghost inventory keeps feature-image evidence separate from content"
            );
            assert_eq!(
                inventory
                    .extra
                    .get("image_refs")
                    .and_then(serde_json::Value::as_array)
                    .map(Vec::len),
                Some(3),
                "the Ghost inventory covers the feature image and both gallery images"
            );
        }
        ("mkdocs", Inventory::MkDocs(inventory)) => {
            assert_eq!(inventory.mode, "inventory");
            assert!(
                inventory.source.root.ends_with("/src/mini-mkdocs"),
                "the MkDocs inventory names its project root"
            );
            assert_eq!(inventory.counts.pages, 8);
            assert_eq!(inventory.counts.pages_in_nav, 7);
            assert_eq!(inventory.counts.pages_not_in_nav, 1);
            assert_eq!(inventory.counts.nav_entries, 11);
            assert_eq!(inventory.counts.snippets, 2);
            assert_eq!(inventory.counts.missing_snippet_targets, 1);
            assert_eq!(inventory.pages.len(), 8);
        }
        ("mastodon", Inventory::Mastodon(inventory)) => {
            assert_eq!(inventory.mode, "inventory");
            assert_eq!(inventory.actor.id, "https://example.com/users/testuser");
            assert!(inventory.actor.actor_json_present);
            assert!(inventory.actor.has_public_key);
            assert_eq!(inventory.activities.create, 12);
            assert_eq!(inventory.activities.announce, 1);
            assert_eq!(
                inventory
                    .extra
                    .get("likes")
                    .and_then(serde_json::Value::as_array)
                    .map(Vec::len),
                Some(2),
                "the Mastodon inventory keeps likes as evidence but does not emit them"
            );
            assert_eq!(
                inventory
                    .extra
                    .get("bookmarks")
                    .and_then(serde_json::Value::as_array)
                    .map(Vec::len),
                Some(1),
                "the Mastodon inventory keeps bookmarks as evidence but does not emit them"
            );
        }
        (mode, inventory) => panic!("{mode} decoded the wrong inventory family: {inventory:?}"),
    }
}

fn completed_inventory_record(
    ws: &Path,
    run_id: &str,
    case: &ModeCase,
    input: &Path,
) -> Option<RunRecord> {
    let inventory_mode = case.inventory_mode?;
    let record = completed_capture_record(ws, run_id, inventory_mode, case.input_flag, input);
    assert_inventory_capture_is_family_evidence(ws, run_id, case);
    Some(record)
}

fn assert_ghost_emit_report(report: &cv_contracts::lab::GhostReport) {
    assert_eq!(report.mode, "emit");
    assert_eq!(report.pages.len(), 6);
    assert_eq!(report.assets.len(), 3);
    assert!(
        report
            .pages
            .iter()
            .all(|page| page.output.starts_with("content/")),
        "every pinned Ghost page output is inside the candidate content tree"
    );
    assert!(
        report
            .assets
            .iter()
            .all(|asset| asset.output.starts_with("content/")),
        "every pinned Ghost image asset is inside the candidate content tree"
    );
    let body_formats: BTreeSet<&str> = report
        .pages
        .iter()
        .map(|page| page.body_format.as_str())
        .collect();
    assert_eq!(
        body_formats,
        BTreeSet::from(["html", "lexical", "mobiledoc"])
    );
    assert!(
        report
            .pages
            .iter()
            .all(|page| page.entity_id != "pages" && page.entity_id != "posts"),
        "the generated Ghost section trunks are not source-post rows"
    );
}

fn assert_mkdocs_emit_report(report: &cv_contracts::lab::MkDocsReport) {
    assert_eq!(report.mode, "emit");
    assert_eq!(report.pages.len(), 8);
    assert_eq!(report.counts.pages, 8);
    assert_eq!(report.counts.trunks, 4);
    assert_eq!(report.counts.satellites, 3);
    assert_eq!(report.counts.generated_trunks, 0);
    assert_eq!(report.counts.unlisted_trunks, 1);
    assert_eq!(report.includes.len(), 1);
    assert_eq!(report.assets.len(), 1);
    assert_eq!(report.events.len(), 29);
    assert!(
        report
            .pages
            .iter()
            .all(|page| page.output.starts_with("content/")),
        "every pinned MkDocs page output is inside the candidate content tree"
    );
    assert_eq!(
        report.includes[0].output, "content/includes/snippets/shared.md",
        "the MkDocs snippet include is structural content, not a page row"
    );
    assert!(
        report.assets[0].output.starts_with("content/"),
        "the pinned MkDocs image asset is inside the candidate content tree"
    );
}

fn assert_mastodon_emit_report(report: &cv_contracts::lab::MastodonReport) {
    assert_eq!(report.mode, "emit");
    assert_eq!(report.pages_emitted, 9);
    assert_eq!(report.pages.len(), 9);
    assert_eq!(report.not_emitted.followers_only, 2);
    assert_eq!(report.not_emitted.direct, 1);
    assert_eq!(report.not_emitted.announce, 1);
    assert_eq!(report.not_emitted.likes, 2);
    assert_eq!(report.not_emitted.bookmarks, 1);
    assert_eq!(report.review.len(), 4);
    assert!(
        report.pages.iter().all(|page| {
            page.id.starts_with("mastodon/") && page.path.starts_with("content/mastodon/")
        }),
        "Mastodon rows are microblog status pages below content/mastodon"
    );
    let replies: BTreeSet<&str> = report
        .pages
        .iter()
        .filter(|page| page.parent.as_deref() == Some("mastodon/1008"))
        .map(|page| page.id.as_str())
        .collect();
    assert_eq!(
        replies,
        BTreeSet::from(["mastodon/1009", "mastodon/1010"]),
        "the pinned self-reply thread keeps its Boris parent chain evidence"
    );
}

fn assert_emit_report_is_family_evidence(ws: &Path, run_id: &str, case: &ModeCase) {
    let report_bytes = std::fs::read(
        store::run_dir(ws, run_id)
            .unwrap()
            .join(store::OUT)
            .join("report.json"),
    )
    .unwrap();
    let report = Report::decode(&report_bytes).expect("pinned report decodes");
    match (case.mode, &report) {
        ("ghost", Report::Ghost(report)) => assert_ghost_emit_report(report),
        ("mkdocs", Report::MkDocs(report)) => assert_mkdocs_emit_report(report),
        ("mastodon", Report::Mastodon(report)) => assert_mastodon_emit_report(report),
        (mode, report) => panic!("{mode} decoded the wrong report family: {report:?}"),
    }
}

fn completed_run_record(ws: &Path, run_id: &str, case: &ModeCase) -> RunRecord {
    let (_input_dir, input) = input_shape();
    if case.inventory_mode.is_some() {
        completed_inventory_record(ws, &format!("{run_id}-inventory"), case, &input)
            .expect("inventory-first modes produce an inventory record");
    }
    let record = completed_capture_record(ws, run_id, case.mode, case.input_flag, &input);
    assert_emit_report_is_family_evidence(ws, run_id, case);
    record
}

pub(crate) fn workspace_with_run(
    case: &ModeCase,
    run_id: &str,
) -> (tempfile::TempDir, PathBuf, RunRecord) {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    write(
        &ws.join("content/index.md"),
        b"---\nid: home\ntitle: Home\n---\nHome\n",
    );
    let record = completed_run_record(&ws, run_id, case);
    (ws_tmp, ws, record)
}

pub(crate) fn adoption_source(root: &Path, run_id: &str, case: &ModeCase) -> AdoptionSource {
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
        "the {} candidate tree keeps its emitted directory and asset layout",
        case.mode
    );
    let markdown: BTreeSet<&str> = case
        .expected_files
        .iter()
        .copied()
        .filter(|relative| relative.ends_with(".md"))
        .collect();
    let report_pages: BTreeSet<&str> = src.pages.iter().map(|page| page.path.as_str()).collect();
    let generated: BTreeSet<&str> = case.unreported_markdown.iter().copied().collect();
    let covered: BTreeSet<&str> = report_pages.union(&generated).copied().collect();
    assert_eq!(
        markdown, covered,
        "{} report rows plus its structural Markdown cover exactly the emitted Markdown tree",
        case.mode
    );
    assert!(
        report_pages.is_disjoint(&generated),
        "{} structural Markdown is not misclassified as source pages",
        case.mode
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

pub(crate) fn landed_base(root: &Path, input: &str, subfolder: Option<&str>) -> PathBuf {
    match subfolder {
        Some(subfolder) => root.join(input).join(subfolder),
        None => root.join(input),
    }
}

pub(crate) fn assert_content_byte_identical(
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

pub(crate) fn assert_captured_asset_references_are_content_confined(
    src: &AdoptionSource,
    case: &ModeCase,
) {
    let sibling_dirs: Vec<String> = std::fs::read_dir(&src.out)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_type().map(|ty| ty.is_dir()).unwrap_or(false))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "content" && name != "provenance")
        .collect();
    assert_eq!(
        sibling_dirs,
        Vec::<String>::new(),
        "the pinned {} capture has no sibling asset tree outside content/",
        case.mode
    );
    for file in src
        .files
        .iter()
        .filter(|file| file.relative.ends_with(".md"))
    {
        let body = std::fs::read_to_string(&file.source).unwrap();
        assert!(
            !body.contains("../"),
            "{} contains a parent-relative reference that may escape the adopted content tree: {}",
            file.relative,
            body.lines()
                .filter(|line| line.contains("../"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    if case.mode == "mkdocs" {
        let include = src
            .files
            .iter()
            .find(|file| file.relative == "includes/snippets/shared.md")
            .expect("the MkDocs include is part of the pinned capture");
        let body = std::fs::read_to_string(&include.source).unwrap();
        assert!(
            !body.starts_with("---\n"),
            "the pinned MkDocs include is structural reusable content, not a frontmatter page"
        );
        let provenance_comment_pages = src
            .files
            .iter()
            .filter(|file| file.relative.ends_with(".md"))
            .filter(|file| {
                std::fs::read_to_string(&file.source)
                    .unwrap()
                    .contains("boris-migration-provenance")
            })
            .count();
        assert_eq!(
            provenance_comment_pages, 8,
            "the pinned MkDocs lab output writes its own provenance comment into every page;              adoption preserves those captured bytes rather than injecting them"
        );
    }
    if case.mode == "mastodon" {
        let status = src
            .files
            .iter()
            .find(|file| file.relative == "mastodon/1001.md")
            .expect("the custom-emoji status is part of the pinned capture");
        let body = std::fs::read_to_string(&status.source).unwrap();
        assert!(
            body.contains(":star:") && !body.contains("emoji_star.png"),
            "the pinned Mastodon lab output keeps custom emoji as text while copying the emoji asset"
        );
    }
}

pub(crate) fn assert_frontmatter_has_no_adoption_provenance(
    root: &Path,
    src: &AdoptionSource,
    case: &ModeCase,
    input: &str,
    subfolder: Option<&str>,
) {
    let non_pages: BTreeSet<&str> = case.non_page_markdown.iter().copied().collect();
    for file in &src.files {
        if !file.relative.ends_with(".md") || non_pages.contains(file.relative.as_str()) {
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
                "source_vault",
                "post_id",
                "post_type",
                "guid",
                "permalink",
                "categories",
                "layout",
                "conversion",
                "provenance",
                "raw_frontmatter",
                "ghost_id",
                "uuid",
                "status_uri",
                "activity_id",
                "object_type",
                "in_reply_to",
                "thread_role",
                "thread_root",
                "nav_title",
                "dropped_front_matter",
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
            "\"run_id\"",
            "\"adoption\"",
        ] {
            assert!(
                !body.contains(forbidden),
                "adoption provenance JSON entered page content in {}: {forbidden}",
                file.relative
            );
        }
        if case.mode != "mkdocs" {
            assert!(
                !body.contains("boris-migration-provenance"),
                "lab provenance comments entered {} page content",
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

pub(crate) fn assert_adoption_sidecars(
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
        expected.as_slice(),
        case.provenance_files,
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
    assert!(
        !run_dir.join("inventory.json").exists(),
        "the inventory document remains run evidence, not copied adoption provenance"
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
        "the sidecar preserves the validated input evidence"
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
            "inventory.json",
            "redirects.json",
            "provenance_manifest.json",
            "attachments_manifest.json",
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

pub(crate) fn assert_validate_strictly_precedes_build(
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

pub(crate) fn assert_no_adoption_sidecar_writes(root: &Path, run_id: &str) {
    let run_dir = root.join(store::DIR).join(run_id);
    for rel in [
        store::PENDING,
        store::ADOPTION,
        "report.json",
        "inventory.json",
        "redirects.json",
        "provenance_manifest.json",
        "attachments_manifest.json",
        "provenance",
    ] {
        assert!(
            !run_dir.join(rel).exists(),
            "zero-write refusal left {rel} at {}",
            run_dir.display()
        );
    }
}

pub(crate) fn try_existing_adoption(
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

pub(crate) fn join_with_timeout<T: Send + 'static>(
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
