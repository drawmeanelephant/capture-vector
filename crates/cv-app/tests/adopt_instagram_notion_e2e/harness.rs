use crate::common;
use cv_contracts::lab::Report;
use cv_core::engine::{CancelToken, EngineSource};
use cv_engine::adopt::{self, AdoptionSource};
use cv_engine::lab as engine_lab;
use cv_store::imports::{self as store, FinishedExit, RunRecord};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::cases::ModeCase;

const LAB_SHIM: &str = include_str!("../../../cv-engine/tests/fake-lab/boris-migration-lab");
const BORIS_SHIM: &str = include_str!("../../../cv-engine/tests/fake-boris/boris");

pub(crate) fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

pub(crate) fn slash(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

pub(crate) fn walk_files(dir: &Path) -> Vec<PathBuf> {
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

pub(crate) fn input_shape(input_flag: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let input = if input_flag == "--tbx" {
        let file = dir.path().join("source.tbx");
        write(&file, b"pinned-input-placeholder\n");
        file
    } else {
        let input = dir.path().join("source");
        std::fs::create_dir_all(&input).unwrap();
        input
    };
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
        ("instagram", Report::Instagram(report)) => {
            assert_eq!(report.schema_version, 3);
            assert_eq!(report.summary.pages, 14);
            assert_eq!(report.pages.len(), 14);
            assert_eq!(report.summary.media_manifest, 14);
            assert_eq!(report.media_manifest.len(), 14);
            assert_eq!(report.summary.missing_media, 3);
            assert_eq!(report.missing_media.len(), 3);
            assert!(
                report
                    .pages
                    .iter()
                    .all(|page| page.output_path.starts_with("content/")),
                "every pinned Instagram page row carries explicit content output authority"
            );
            assert_eq!(
                report
                    .media_manifest
                    .iter()
                    .filter(|media| media.content_asset.is_some())
                    .count(),
                11,
                "the pinned Instagram capture copies every present record media file"
            );
            assert!(
                report
                    .media_manifest
                    .iter()
                    .filter_map(|media| media.content_asset.as_deref())
                    .all(|output| output.starts_with("content/") && output.contains(".assets/")),
                "Instagram media authority names page-local assets inside the content candidate"
            );
            assert!(
                report
                    .media_manifest
                    .iter()
                    .filter(|media| media.status == "missing")
                    .all(|media| media.content_asset.is_none()
                        && media.reference.is_none()
                        && media.trunk_asset.is_none()
                        && media.trunk_reference.is_none()),
                "missing Instagram media carries truthful null destination fields"
            );
        }
        ("notion", Report::Notion(report)) => {
            assert_eq!(report.schema_version, 2);
            assert_eq!(report.summary.pages, 9);
            assert_eq!(report.pages.len(), 9);
            assert_eq!(report.summary.media, 2);
            assert_eq!(report.media.len(), 2);
            assert_eq!(report.summary.links_unresolved, 1);
            assert_eq!(report.summary.links_ambiguous, 1);
            assert_eq!(report.summary.databases, 1);
            assert!(
                report
                    .pages
                    .iter()
                    .all(|page| page.output_path.starts_with("content/")),
                "every pinned Notion page row carries explicit content output authority"
            );
            let diagram = report
                .media
                .iter()
                .find(|media| media.source_path.ends_with("diagram.png"))
                .expect("the pinned Notion report carries its shared diagram");
            assert_eq!(
                diagram.copies.len(),
                2,
                "the shared Notion diagram is duplicated once per referencing page"
            );
            assert!(
                diagram.copies.iter().all(|copy| copy.copied
                    && copy.output_path.starts_with("content/")
                    && copy.output_path.contains(".assets/")
                    && !copy.reference.starts_with("../")),
                "Notion media authority names page-local copies inside the content candidate"
            );
            assert!(
                report
                    .media
                    .iter()
                    .any(|media| !media.referenced && !media.copied && media.copies.is_empty()),
                "unreferenced Notion media remains evidence-only"
            );
        }
        (mode, report) => panic!("{mode} decoded the wrong report family: {report:?}"),
    }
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
    let (_input_dir, input) = input_shape(case.input_flag);
    let record = completed_capture_record(&ws, run_id, case.mode, case.input_flag, &input);
    assert_emit_report_is_family_evidence(&ws, run_id, case);
    (ws_tmp, ws, record)
}

pub(crate) fn workspace_with_capture(
    mode: &str,
    input_flag: &str,
    run_id: &str,
) -> (tempfile::TempDir, PathBuf, RunRecord) {
    let ws_tmp = tempfile::tempdir().unwrap();
    let ws = ws_tmp.path().canonicalize().unwrap();
    write(
        &ws.join("content/index.md"),
        b"---\nid: home\ntitle: Home\n---\nHome\n",
    );
    let (_input_dir, input) = input_shape(input_flag);
    let record = completed_capture_record(&ws, run_id, mode, input_flag, &input);
    (ws_tmp, ws, record)
}

pub(crate) fn adoption_source(root: &Path, run_id: &str, case: &ModeCase) -> AdoptionSource {
    let src = adopt::source(root, run_id).expect("a real captured run record is adoptable");
    assert_eq!(src.mode, case.mode);
    assert_eq!(
        src.pages.len(),
        case.expected_page_rows,
        "the report contributes exactly the explicit page-output rows"
    );
    let actual_files: Vec<&str> = src
        .files
        .iter()
        .map(|file| file.relative.as_str())
        .collect();
    assert_eq!(
        actual_files.as_slice(),
        case.expected_files,
        "the {} candidate tree keeps its emitted directory layout",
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
    src
}
