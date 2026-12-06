//! `cv_engine::content_audit` against a stub audit binary: discovery, gate,
//! exact argv, pre-spawn refusals, cancellation, exit classes, and bounded
//! artifact evidence. The stub is POSIX, so these run on Unix only.
#![cfg(unix)]

mod common;

use common::install_executable;
use cv_core::engine::EngineSource;
use cv_engine::content_audit::{
    self, AuditArtifactEvidence, AuditError, AuditExit, AuditFormat, AuditMode, AuditRun,
    ContentAuditIdentity, FailOn, OutputPathTransition, PINNED, PageFamily,
};
use cv_engine::error::EngineError;
use cv_engine::exit::ExitOutcome;
use cv_engine::locate::Locator;
use cv_engine::proc::CancelToken;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const STUB: &str = include_str!("fake-content-audit/boris-content-audit");

struct FakeAudit {
    dir: tempfile::TempDir,
    bin: PathBuf,
}

impl FakeAudit {
    fn new(version: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join(content_audit::exe_name());
        install_executable(&bin, STUB);
        let f = Self { dir, bin };
        f.set("version.txt", &format!("{version}\n"));
        f.set(
            "build-info.txt",
            &format!(
                "{{\"format\":\"{}\",\"schemaVersion\":\"{}\",\"version\":\"{}\",\"vcsRevision\":\"{}\"}}\n",
                PINNED.build_info_format,
                PINNED.build_info_schema_version,
                PINNED.tool_id,
                PINNED.commit
            ),
        );
        f
    }

    fn set(&self, rel: &str, s: &str) {
        self.set_bytes(rel, s.as_bytes());
    }

    fn set_bytes(&self, rel: &str, bytes: &[u8]) {
        std::fs::write(self.dir.path().join(rel), bytes).unwrap();
    }

    fn unset(&self, rel: &str) {
        let _ = std::fs::remove_file(self.dir.path().join(rel));
    }

    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(rel)).ok()
    }

    fn clear_invocations(&self) {
        self.unset("argv.log");
        self.unset("cwd.log");
    }

    fn identity(&self) -> ContentAuditIdentity {
        content_audit::gate(
            EngineSource::EnvOverride,
            &self.bin,
            self.dir.path(),
            PINNED,
        )
        .unwrap()
    }
}

struct Workspace {
    _t: tempfile::TempDir,
    root: PathBuf,
    content: PathBuf,
    out: PathBuf,
}

fn workspace() -> Workspace {
    let t = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(t.path()).unwrap();
    let root = base.join("workspace with spaces");
    let content = root.join("content");
    std::fs::create_dir_all(&content).unwrap();
    let out = root.join("audit out");
    Workspace {
        _t: t,
        root,
        content,
        out,
    }
}

fn audit_run(root: &Path, out: PathBuf) -> AuditRun {
    AuditRun {
        mode: AuditMode::Poetry,
        root: root.to_path_buf(),
        content_root: PathBuf::from("content"),
        out,
        policy: None,
        previous_report: None,
        rule_pack: None,
        previous_findings: None,
        collections: Vec::new(),
        format: AuditFormat::Json,
        fail_on: FailOn::Structural,
        quiet: false,
        revision: None,
        page_family: PageFamily::Markdown,
    }
}

fn write_expected_artifact_tree(dir: &Path, format: AuditFormat) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join(content_audit::OUTPUT_MARKER),
        content_audit::OUTPUT_MARKER_BYTES,
    )
    .unwrap();
    if format.includes_json() {
        std::fs::write(dir.join("report.json"), b"json artifact\n").unwrap();
        std::fs::write(dir.join("report.v2.json"), b"json v2 artifact\n").unwrap();
    }
    if format.includes_markdown() {
        std::fs::write(dir.join("REPORT.md"), b"markdown artifact\n").unwrap();
    }
    if format.includes_html() {
        let site = dir.join("site");
        std::fs::create_dir_all(&site).unwrap();
        for rel in [
            "index.html",
            "coverage.html",
            "density.html",
            "alignment.html",
            "exceptions.html",
            "changes.html",
            "audit.css",
        ] {
            std::fs::write(site.join(rel), b"html artifact\n").unwrap();
        }
    }
}

fn install_replay(fake: &FakeAudit, format: AuditFormat) -> PathBuf {
    let replay = fake.dir.path().join("replay");
    let _ = std::fs::remove_dir_all(&replay);
    write_expected_artifact_tree(&replay, format);
    replay
}

fn clear_replay(fake: &FakeAudit) {
    let _ = std::fs::remove_dir_all(fake.dir.path().join("replay"));
}

fn run_at(
    id: &ContentAuditIdentity,
    ws: &Workspace,
    format: AuditFormat,
    code: u8,
) -> cv_engine::content_audit::AuditOutput {
    let mut audit = audit_run(
        &ws.root,
        ws.root.join(format!("out-{code}-{}", format.cli_name())),
    );
    audit.format = format;
    audit.quiet = true;
    content_audit::run(id, &audit, &CancelToken::new()).unwrap()
}

fn install_generic_replay(fake: &FakeAudit, baseline: bool) -> PathBuf {
    let replay = fake.dir.path().join("replay");
    let _ = std::fs::remove_dir_all(&replay);
    std::fs::create_dir_all(&replay).unwrap();
    std::fs::write(
        replay.join(content_audit::OUTPUT_MARKER),
        content_audit::OUTPUT_MARKER_BYTES,
    )
    .unwrap();
    std::fs::write(replay.join("findings.v1.json"), b"findings artifact\n").unwrap();
    if baseline {
        std::fs::write(replay.join("baseline.v1.json"), b"baseline artifact\n").unwrap();
    }
    replay
}

#[test]
fn generic_mode_receives_exact_disjoint_argv_and_hashes_expected_artifacts() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    fake.clear_invocations();
    install_generic_replay(&fake, true);
    fake.set("exit-code.txt", "0");
    let ws = workspace();
    let pack = ws.content.join("rules pack.json");
    let previous = ws.content.join("previous findings.json");
    std::fs::write(&pack, b"rule pack bytes").unwrap();
    std::fs::write(&previous, b"previous findings bytes").unwrap();
    let mut audit = audit_run(&ws.root, ws.out.clone());
    audit.mode = AuditMode::Generic;
    audit.rule_pack = Some(pack.clone());
    audit.previous_findings = Some(previous.clone());
    audit.quiet = true;
    let output = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();

    let want = format!(
        "--mode=generic\n--root={}\n--content-root=content\n--out={}\n--rules={}\n--previous-findings={}\n--quiet\n",
        ws.root.display(),
        ws.out.display(),
        pack.display(),
        previous.display()
    );
    assert_eq!(fake.read("argv.log").unwrap(), want);
    assert!(!want.contains("--format="));
    assert!(!want.contains("--fail-on="));
    assert!(!want.contains("--policy="));
    assert_eq!(output.process_exit, AuditExit::CompletedNoSelectedFindings);
    match &output.artifacts {
        AuditArtifactEvidence::ConsistentWithPinnedPublication { paths, .. } => {
            let names: Vec<_> = paths
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            assert_eq!(
                names,
                vec![
                    content_audit::OUTPUT_MARKER,
                    "findings.v1.json",
                    "baseline.v1.json"
                ]
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn generic_exit_one_is_not_completion_evidence() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    install_generic_replay(&fake, false);
    fake.set("exit-code.txt", "1");
    let ws = workspace();
    let pack = ws.content.join("rules.json");
    std::fs::write(&pack, b"rule pack bytes").unwrap();
    let mut audit = audit_run(&ws.root, ws.out.clone());
    audit.mode = AuditMode::Generic;
    audit.rule_pack = Some(pack);
    let output = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();
    assert_eq!(output.process_exit, AuditExit::SystemFailure);
    assert_eq!(
        output.artifacts,
        AuditArtifactEvidence::NotCompletionEvidence
    );
    assert!(output.system_or_evidence_failure());
    assert!(output.publication_consistent_paths().is_none());
}

#[test]
fn generic_stderr_is_capped_at_the_process_capture_boundary() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    install_generic_replay(&fake, false);
    fake.set("exit-code.txt", "1");
    fake.set_bytes("stderr.txt", &vec![b'x'; 8 * 1024 * 1024 + 17]);
    let ws = workspace();
    let pack = ws.content.join("rules.json");
    std::fs::write(&pack, b"{}").unwrap();
    let mut audit = audit_run(&ws.root, ws.out);
    audit.mode = AuditMode::Generic;
    audit.rule_pack = Some(pack);
    let err = content_audit::run(&id, &audit, &CancelToken::new()).unwrap_err();
    assert!(matches!(
        &err,
        AuditError::Engine(EngineError::OutputLimitExceeded {
            stream: "stderr",
            ..
        })
    ));
}

#[test]
fn generic_mode_rejects_mode_invalid_inputs_before_spawn() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    let pack = ws.content.join("rules.json");
    std::fs::write(&pack, b"{}").unwrap();
    for (name, mutate) in [
        (
            "missing rule pack",
            Box::new(|audit: &mut AuditRun| audit.rule_pack = None) as Box<dyn Fn(&mut AuditRun)>,
        ),
        (
            "poetry policy",
            Box::new(|audit: &mut AuditRun| audit.policy = Some(pack.clone())),
        ),
        (
            "collection filter",
            Box::new(|audit: &mut AuditRun| audit.collections = vec!["posts".into()]),
        ),
        (
            "non-markdown family",
            Box::new(|audit: &mut AuditRun| audit.page_family = PageFamily::Textile),
        ),
    ] {
        fake.clear_invocations();
        let mut audit = audit_run(&ws.root, ws.out.clone());
        audit.mode = AuditMode::Generic;
        audit.rule_pack = Some(pack.clone());
        mutate(&mut audit);
        assert!(
            matches!(
                content_audit::run(&id, &audit, &CancelToken::new()),
                Err(AuditError::ModeInput { .. })
            ),
            "{name}"
        );
        assert_eq!(fake.read("argv.log"), None, "{name} spawned");
    }

    let outside = tempfile::tempdir().unwrap();
    let outside_pack = outside.path().join("rules.json");
    std::fs::write(&outside_pack, b"{}").unwrap();
    let mut audit = audit_run(&ws.root, ws.out.clone());
    audit.mode = AuditMode::Generic;
    audit.rule_pack = Some(outside_pack);
    assert!(matches!(
        content_audit::run(&id, &audit, &CancelToken::new()),
        Err(AuditError::InputInvalid {
            flag: "--rules",
            ..
        })
    ));
    assert_eq!(fake.read("argv.log"), None, "outside rule pack spawned");
}

fn filesystem_aliases(existing: &Path, alias: &Path) -> bool {
    let Some(existing_identity) = cv_engine::file_identity::identity(existing) else {
        return false;
    };
    cv_engine::file_identity::identity(alias) == Some(existing_identity)
}

#[test]
fn located_on_path_and_gated_with_build_info_as_evidence_only() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let loc = Locator {
        path_var: Some(std::env::join_paths([fake.dir.path()]).unwrap()),
        ..Locator::default()
    };
    let id = content_audit::locate(&loc, fake.dir.path(), PINNED).unwrap();
    assert_eq!(id.source, EngineSource::Path);
    assert_eq!(id.path, fake.bin);
    assert_eq!(id.tool_id, PINNED.tool_id);
    assert!(
        id.build_info_raw
            .unwrap()
            .contains(PINNED.build_info_format)
    );
    assert_eq!(fake.read("argv.log").unwrap(), "--version\n--build-info\n");
}

#[test]
fn wrong_version_tool_ids_are_typed_mismatches() {
    for found in ["boris-content-audit/0.1.0", "boris/2026.12.0", ""] {
        let fake = FakeAudit::new(found);
        match content_audit::gate(EngineSource::Bundled, &fake.bin, fake.dir.path(), PINNED) {
            Err(AuditError::VersionMismatch {
                found: f, expected, ..
            }) => {
                assert_eq!(f, found);
                assert_eq!(expected, PINNED.tool_id);
            }
            other => panic!("{found}: {other:?}"),
        }
    }
}

#[test]
fn version_gate_requires_exact_pinned_stdout_bytes() {
    let control = FakeAudit::new(PINNED.tool_id);
    assert_eq!(
        control.identity().tool_id,
        PINNED.tool_id,
        "control must match the upstream LF-terminated line"
    );

    let mut invalid_utf8 = PINNED.tool_id.as_bytes().to_vec();
    invalid_utf8.extend([0xff, b'\n']);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("missing newline", PINNED.tool_id.as_bytes().to_vec()),
        (
            "extra line",
            format!("{}\nextra\n", PINNED.tool_id).into_bytes(),
        ),
        (
            "leading whitespace",
            format!(" {}\n", PINNED.tool_id).into_bytes(),
        ),
        (
            "trailing whitespace",
            format!("{} \n", PINNED.tool_id).into_bytes(),
        ),
        (
            "carriage-return line ending",
            format!("{}\r\n", PINNED.tool_id).into_bytes(),
        ),
        ("non-UTF8 bytes", invalid_utf8),
    ];
    for (name, bytes) in cases {
        let fake = FakeAudit::new(PINNED.tool_id);
        fake.set_bytes("version.txt", &bytes);
        assert!(
            matches!(
                content_audit::gate(EngineSource::Bundled, &fake.bin, fake.dir.path(), PINNED),
                Err(AuditError::VersionMismatch { .. })
            ),
            "{name} must not pass the exact byte gate"
        );
    }
}

#[test]
fn a_pre_cancelled_gate_never_spawns_the_version_probe() {
    let fake = FakeAudit::new(PINNED.tool_id);
    fake.clear_invocations();
    let cancel = CancelToken::new();
    cancel.cancel();
    let err = content_audit::gate_with_cancel(
        EngineSource::EnvOverride,
        &fake.bin,
        fake.dir.path(),
        PINNED,
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(err, AuditError::Engine(EngineError::Cancelled)));
    assert!(fake.read("argv.log").is_none());
}

#[test]
fn nonzero_version_probe_never_passes_the_gate() {
    let fake = FakeAudit::new(PINNED.tool_id);
    fake.set("version-exit-code.txt", "3");
    assert!(matches!(
        content_audit::gate(EngineSource::Path, &fake.bin, fake.dir.path(), PINNED),
        Err(AuditError::Engine(EngineError::Abnormal(
            ExitOutcome::Exited { code: 3 }
        )))
    ));
}

#[test]
fn build_info_probe_failure_does_not_block_a_valid_version_gate() {
    let fake = FakeAudit::new(PINNED.tool_id);
    fake.set("build-info-exit-code.txt", "2");
    let id = fake.identity();
    assert_eq!(id.tool_id, PINNED.tool_id);
    assert_eq!(id.build_info_raw, None);
}

#[test]
fn fake_receives_exact_single_element_flag_values_in_order() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    fake.clear_invocations();
    let ws = workspace();
    std::fs::create_dir(&ws.out).unwrap();
    let policy = ws.content.join("policy file.json");
    let previous = ws.out.join("report.json");
    std::fs::write(&policy, b"policy").unwrap();
    std::fs::write(&previous, b"previous").unwrap();
    let collections = vec![
        "zeta".to_string(),
        "has space".to_string(),
        "-leading-dash".to_string(),
        "equals=inside".to_string(),
        "quote'inside\"".to_string(),
        "alpha".to_string(),
    ];
    let revision = "rev spaces equals=inside quote'\" -leading".to_string();
    let mut audit = audit_run(&ws.root, ws.out.clone());
    audit.policy = Some(policy.clone());
    audit.previous_report = Some(previous.clone());
    audit.collections = collections.clone();
    audit.format = AuditFormat::Json;
    audit.fail_on = FailOn::Policy;
    audit.quiet = true;
    audit.revision = Some(revision.clone());
    audit.page_family = PageFamily::Cooklang;
    content_audit::run(&id, &audit, &CancelToken::new()).unwrap();

    let mut want = format!(
        "--mode=poetry\n--root={}\n--content-root=content\n--cooklang\n--out={}\n--policy={}\n--previous-report={}\n",
        ws.root.display(),
        ws.out.display(),
        policy.display(),
        previous.display()
    );
    for collection in &collections {
        want.push_str(&format!("--collection={collection}\n"));
    }
    want.push_str(&format!(
        "--format=json\n--quiet\n--fail-on=policy\n--revision={revision}\n"
    ));
    assert_eq!(fake.read("argv.log").unwrap(), want);
    assert_eq!(
        fake.read("cwd.log").unwrap().trim(),
        ws.root.to_str().unwrap()
    );
}

#[test]
fn root_input_workspace_is_refused_before_spawn() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    fake.clear_invocations();
    let ws = workspace();
    let mut audit = audit_run(&ws.root, ws.out);
    audit.content_root = PathBuf::from(".");
    let err = content_audit::run(&id, &audit, &CancelToken::new()).unwrap_err();
    assert!(
        matches!(err, AuditError::UnsupportedWorkspace { .. }),
        "{err:?}"
    );
    assert!(fake.read("argv.log").is_none());
}

#[test]
fn overlap_and_missing_policy_refusals_never_spawn() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();

    fake.clear_invocations();
    let overlapping = audit_run(&ws.root, ws.content.join("out"));
    let err = content_audit::run(&id, &overlapping, &CancelToken::new()).unwrap_err();
    assert!(matches!(err, AuditError::Overlap { .. }), "{err:?}");
    assert!(fake.read("argv.log").is_none());

    fake.clear_invocations();
    let mut missing_policy = audit_run(&ws.root, ws.out.clone());
    missing_policy.policy = Some(ws.root.join("missing-policy.json"));
    let err = content_audit::run(&id, &missing_policy, &CancelToken::new()).unwrap_err();
    assert!(
        matches!(
            err,
            AuditError::InputPath {
                flag: "--policy",
                ..
            }
        ),
        "{err:?}"
    );
    assert!(fake.read("argv.log").is_none());
}

#[test]
fn case_only_output_alias_overlap_follows_the_temp_volume_behavior() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    install_replay(&fake, AuditFormat::Json);
    let ws = workspace();
    let aliased_content = ws.root.join("Content");
    let aliases = filesystem_aliases(&ws.content, &aliased_content);
    fake.clear_invocations();
    let mut audit = audit_run(&ws.root, aliased_content.join("audit"));
    audit.quiet = true;
    let result = content_audit::run(&id, &audit, &CancelToken::new());
    if aliases {
        assert!(
            matches!(result, Err(AuditError::Overlap { .. })),
            "case alias must be refused on this volume: {result:?}"
        );
        assert!(fake.read("argv.log").is_none());
    } else {
        assert!(
            result.is_ok(),
            "distinct case-only paths remain distinct on this volume: {result:?}"
        );
    }
}

#[test]
fn unicode_output_alias_overlap_follows_the_temp_volume_behavior() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    install_replay(&fake, AuditFormat::Json);
    let ws = workspace();
    let nfc = "caf\u{e9}";
    let nfd = "cafe\u{301}";
    let content = ws.root.join(nfc);
    std::fs::create_dir(&content).unwrap();
    let aliased_content = ws.root.join(nfd);
    let aliases = filesystem_aliases(&content, &aliased_content);
    fake.clear_invocations();
    let mut audit = audit_run(&ws.root, aliased_content.join("audit"));
    audit.content_root = PathBuf::from(nfc);
    audit.quiet = true;
    let result = content_audit::run(&id, &audit, &CancelToken::new());
    if aliases {
        assert!(
            matches!(result, Err(AuditError::Overlap { .. })),
            "Unicode alias must be refused on this volume: {result:?}"
        );
        assert!(fake.read("argv.log").is_none());
    } else {
        assert!(
            result.is_ok(),
            "distinct Unicode spellings remain distinct on this volume: {result:?}"
        );
    }
}

#[test]
fn symlinked_output_and_content_spellings_never_spawn() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    let outside = ws.root.parent().unwrap().join("outside-content");
    std::fs::create_dir_all(&outside).unwrap();

    fake.clear_invocations();
    let link_parent = ws.root.parent().unwrap().join("linked-parent");
    std::os::unix::fs::symlink(&ws.root, &link_parent).unwrap();
    let out_through_link = audit_run(&ws.root, link_parent.join("audit"));
    let err = content_audit::run(&id, &out_through_link, &CancelToken::new()).unwrap_err();
    assert!(matches!(err, AuditError::OutPath { .. }), "{err:?}");
    assert!(fake.read("argv.log").is_none());

    fake.clear_invocations();
    std::fs::remove_dir(&ws.content).unwrap();
    std::os::unix::fs::symlink(&outside, &ws.content).unwrap();
    let linked_content = audit_run(&ws.root, ws.out.clone());
    let err = content_audit::run(&id, &linked_content, &CancelToken::new()).unwrap_err();
    assert!(
        matches!(
            err,
            AuditError::InputSymlink {
                flag: "--content-root",
                ..
            }
        ),
        "{err:?}"
    );
    assert!(fake.read("argv.log").is_none());
}

#[test]
fn pre_cancelled_token_never_spawns() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    fake.clear_invocations();
    let ws = workspace();
    let cancel = CancelToken::new();
    cancel.cancel();
    let err = content_audit::run(&id, &audit_run(&ws.root, ws.out), &cancel).unwrap_err();
    assert!(
        matches!(err, AuditError::Engine(EngineError::Cancelled)),
        "{err:?}"
    );
    assert!(fake.read("argv.log").is_none());
}

#[test]
fn cancellation_kills_the_audit_process_tree_in_bounded_time() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    fake.set("hold", "");
    let ws = workspace();
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        c2.cancel();
    });
    let start = Instant::now();
    let result = content_audit::run(&id, &audit_run(&ws.root, ws.out), &cancel);
    canceller.join().unwrap();
    assert!(
        matches!(result, Err(AuditError::Engine(EngineError::Cancelled))),
        "{result:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn generic_cancellation_uses_the_same_process_tree_boundary() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    fake.set("hold", "");
    let ws = workspace();
    let pack = ws.content.join("rules.json");
    std::fs::write(&pack, b"{}").unwrap();
    let mut audit = audit_run(&ws.root, ws.out);
    audit.mode = AuditMode::Generic;
    audit.rule_pack = Some(pack);
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        c2.cancel();
    });
    let start = Instant::now();
    let result = content_audit::run(&id, &audit, &cancel);
    canceller.join().unwrap();
    assert!(
        matches!(result, Err(AuditError::Engine(EngineError::Cancelled))),
        "{result:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn audit_exit_classes_map_and_exit_one_with_consistent_artifacts_is_not_failure() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    install_replay(&fake, AuditFormat::Json);
    for (code, exit) in [
        (0, AuditExit::CompletedNoSelectedFindings),
        (1, AuditExit::CompletedWithSelectedFindings),
        (2, AuditExit::UsageError),
        (3, AuditExit::IoOrOwnershipError),
        (4, AuditExit::ContractInputError),
        (5, AuditExit::SystemFailure),
        (137, AuditExit::SystemFailure),
    ] {
        fake.set("exit-code.txt", &code.to_string());
        let done = run_at(&id, &ws, AuditFormat::Json, code);
        assert_eq!(done.process_exit, exit, "{code}");
        if code <= 1 {
            assert!(
                matches!(
                    done.artifacts,
                    AuditArtifactEvidence::ConsistentWithPinnedPublication { .. }
                ),
                "{code}"
            );
            assert_eq!(done.publication_consistent_paths().unwrap().len(), 3);
            assert!(!done.system_or_evidence_failure());
        } else {
            assert_eq!(
                done.artifacts,
                AuditArtifactEvidence::NotCompletionEvidence,
                "{code}"
            );
            assert!(done.publication_consistent_paths().is_none());
        }
    }
}

#[test]
fn external_signal_is_system_failure_not_an_audit_outcome() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    fake.set("signal.txt", "");
    install_replay(&fake, AuditFormat::Json);
    let ws = workspace();
    let done = run_at(&id, &ws, AuditFormat::Json, 90);
    assert_eq!(done.process_exit, AuditExit::SystemFailure);
    assert!(matches!(
        done.outcome,
        ExitOutcome::Signaled { .. } | ExitOutcome::Exited { .. }
    ));
    assert_eq!(done.artifacts, AuditArtifactEvidence::NotCompletionEvidence);
}

#[test]
fn missing_json_artifact_makes_completed_run_publication_inconsistent() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    let replay = install_replay(&fake, AuditFormat::Json);
    std::fs::remove_file(replay.join("report.v2.json")).unwrap();
    fake.set("exit-code.txt", "1");
    let done = run_at(&id, &ws, AuditFormat::Json, 1);
    assert_eq!(done.process_exit, AuditExit::CompletedWithSelectedFindings);
    match done.artifacts {
        AuditArtifactEvidence::InconsistentWithPinnedPublication {
            ref missing,
            ref invalid,
            ..
        } => {
            assert!(missing.iter().any(|p| p.ends_with("report.v2.json")));
            assert!(invalid.is_empty());
        }
        other => panic!("{other:?}"),
    }
    assert!(done.publication_consistent_paths().is_none());
    assert!(done.system_or_evidence_failure());
}

#[test]
fn wrong_marker_bytes_make_completed_run_publication_inconsistent() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    let replay = install_replay(&fake, AuditFormat::Json);
    std::fs::write(
        replay.join(content_audit::OUTPUT_MARKER),
        b"format=boris-content-audit\nschema_version=2\n",
    )
    .unwrap();
    fake.set("exit-code.txt", "0");
    let done = run_at(&id, &ws, AuditFormat::Json, 0);
    match done.artifacts {
        AuditArtifactEvidence::InconsistentWithPinnedPublication { ref invalid, .. } => {
            assert!(
                invalid
                    .iter()
                    .any(|p| p.ends_with(content_audit::OUTPUT_MARKER))
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(done.publication_consistent_paths().is_none());
}

#[test]
fn markdown_html_and_all_artifact_unions_can_be_publication_consistent() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    fake.set("exit-code.txt", "0");
    for (format, count) in [
        (AuditFormat::Markdown, 2),
        (AuditFormat::Html, 8),
        (AuditFormat::All, 11),
    ] {
        install_replay(&fake, format);
        let done = run_at(&id, &ws, format, 200 + count as u8);
        assert_eq!(done.process_exit, AuditExit::CompletedNoSelectedFindings);
        match done.artifacts {
            AuditArtifactEvidence::ConsistentWithPinnedPublication { ref paths, .. } => {
                assert_eq!(paths.len(), count)
            }
            other => panic!("{format:?}: {other:?}"),
        }
        assert_eq!(done.publication_consistent_paths().unwrap().len(), count);
    }
}

#[test]
fn structurally_valid_tree_is_not_completion_evidence_for_exit_two_three_or_four() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    clear_replay(&fake);
    let ws = workspace();
    for code in [2_u8, 3, 4] {
        let out = ws.root.join(format!("preexisting-{code}"));
        write_expected_artifact_tree(&out, AuditFormat::Json);
        fake.set("exit-code.txt", &code.to_string());
        let mut audit = audit_run(&ws.root, out);
        audit.quiet = true;
        let done = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();
        assert_eq!(
            done.artifacts,
            AuditArtifactEvidence::NotCompletionEvidence,
            "{code}"
        );
        assert!(done.publication_consistent_paths().is_none(), "{code}");
    }
}

#[test]
fn no_op_exit_zero_and_one_do_not_adopt_a_preexisting_artifact_tree() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    clear_replay(&fake);
    let ws = workspace();
    for code in [0_u8, 1] {
        let out = ws.root.join(format!("stale-no-op-{code}"));
        write_expected_artifact_tree(&out, AuditFormat::Json);
        fake.set("exit-code.txt", &code.to_string());
        let mut audit = audit_run(&ws.root, out);
        audit.quiet = true;
        let done = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();
        match done.artifacts {
            AuditArtifactEvidence::InconsistentWithPinnedPublication {
                ref same_object_at_path,
                ref identity_unknown,
                output_transition,
                ..
            } => {
                assert_eq!(
                    same_object_at_path.len(),
                    3,
                    "exit {code}: {same_object_at_path:?}"
                );
                assert!(
                    identity_unknown.is_empty(),
                    "exit {code}: {identity_unknown:?}"
                );
                assert_eq!(
                    output_transition,
                    OutputPathTransition::DirectoryIdentityUnchanged
                );
            }
            other => panic!("exit {code} adopted stale output: {other:?}"),
        }
        assert!(done.publication_consistent_paths().is_none(), "exit {code}");
        assert!(done.system_or_evidence_failure(), "exit {code}");
    }
}

#[test]
fn hardlinked_same_object_artifacts_are_not_publication_consistent() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    clear_replay(&fake);
    let ws = workspace();
    let out = ws.root.join("hardlinked-stale-output");
    write_expected_artifact_tree(&out, AuditFormat::Json);
    fake.set("hardlink-out", "");
    fake.set("exit-code.txt", "0");
    let mut audit = audit_run(&ws.root, out);
    audit.quiet = true;
    let done = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();
    match done.artifacts {
        AuditArtifactEvidence::InconsistentWithPinnedPublication {
            ref same_object_at_path,
            ref identity_unknown,
            output_transition,
            ..
        } => {
            assert_eq!(same_object_at_path.len(), 3, "{same_object_at_path:?}");
            assert!(identity_unknown.is_empty(), "{identity_unknown:?}");
            assert_eq!(
                output_transition,
                OutputPathTransition::DirectoryIdentityChanged
            );
        }
        other => panic!("hardlinked stale objects were accepted: {other:?}"),
    }
    assert!(done.publication_consistent_paths().is_none());
}

#[test]
fn in_place_partial_rewrites_are_publication_inconsistent() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    let out = ws.root.join("stale-partial-rewrite");
    write_expected_artifact_tree(&out, AuditFormat::Json);
    let replay = fake.dir.path().join("replay");
    let _ = std::fs::remove_dir_all(&replay);
    std::fs::create_dir(&replay).unwrap();
    std::fs::write(replay.join("report.json"), b"rewritten artifact\n").unwrap();
    fake.set("inplace", "");
    fake.set("exit-code.txt", "0");
    let mut audit = audit_run(&ws.root, out.clone());
    audit.quiet = true;
    let done = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();
    assert_eq!(
        std::fs::read(out.join("report.json")).unwrap(),
        b"rewritten artifact\n"
    );
    match done.artifacts {
        AuditArtifactEvidence::InconsistentWithPinnedPublication {
            ref same_object_at_path,
            ref identity_unknown,
            output_transition,
            ..
        } => {
            assert!(
                same_object_at_path
                    .iter()
                    .any(|p| p.ends_with(content_audit::OUTPUT_MARKER)),
                "{same_object_at_path:?}"
            );
            assert!(
                same_object_at_path
                    .iter()
                    .any(|p| p.ends_with("report.v2.json")),
                "{same_object_at_path:?}"
            );
            assert!(identity_unknown.is_empty(), "{identity_unknown:?}");
            assert_eq!(
                output_transition,
                OutputPathTransition::DirectoryIdentityUnchanged
            );
        }
        other => panic!("partial in-place rewrite was accepted: {other:?}"),
    }
    assert!(done.publication_consistent_paths().is_none());
}

#[test]
fn zero_length_required_reports_are_publication_inconsistent() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    let ws = workspace();
    let replay = install_replay(&fake, AuditFormat::Json);
    std::fs::write(replay.join("report.json"), b"").unwrap();
    std::fs::write(replay.join("report.v2.json"), b"").unwrap();
    fake.set("exit-code.txt", "0");
    let done = run_at(&id, &ws, AuditFormat::Json, 0);
    match done.artifacts {
        AuditArtifactEvidence::InconsistentWithPinnedPublication { ref invalid, .. } => {
            assert!(invalid.iter().any(|p| p.ends_with("report.json")));
            assert!(invalid.iter().any(|p| p.ends_with("report.v2.json")));
        }
        other => panic!("zero-length reports were accepted: {other:?}"),
    }
    assert!(done.publication_consistent_paths().is_none());
}

#[test]
fn atomic_replacement_of_marked_output_is_publication_consistent() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    install_replay(&fake, AuditFormat::Json);
    let ws = workspace();
    let out = ws.root.join("republished-output");
    write_expected_artifact_tree(&out, AuditFormat::Json);
    fake.set("exit-code.txt", "1");
    let mut audit = audit_run(&ws.root, out);
    audit.quiet = true;
    let done = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();
    assert_eq!(done.process_exit, AuditExit::CompletedWithSelectedFindings);
    assert!(
        matches!(
            done.artifacts,
            AuditArtifactEvidence::ConsistentWithPinnedPublication { .. }
        ),
        "atomic republication must remain usable: {:?}",
        done.artifacts
    );
    assert_eq!(done.publication_consistent_paths().unwrap().len(), 3);
}

#[test]
fn hidden_tree_rename_is_inside_the_publication_consistency_boundary() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    clear_replay(&fake);
    fake.set("rename-only", "");
    fake.set("exit-code.txt", "0");
    let ws = workspace();
    let out = ws.root.join("hidden-rename-output");
    let mut hidden_os = out.as_os_str().to_os_string();
    hidden_os.push(".hidden");
    let hidden = PathBuf::from(hidden_os);
    write_expected_artifact_tree(&hidden, AuditFormat::Json);

    let mut audit = audit_run(&ws.root, out);
    audit.quiet = true;
    let done = content_audit::run(&id, &audit, &CancelToken::new()).unwrap();

    // Filesystem observations cannot distinguish this hidden rename from a
    // compliant first publication. The evidence contract therefore accepts it
    // only as publication-shape consistency, never as causal proof. Rejecting
    // it would also reject genuine first publications without solving
    // causality.
    match done.artifacts {
        content_audit::AuditArtifactEvidence::ConsistentWithPinnedPublication {
            ref paths,
            output_transition,
        } => {
            assert_eq!(paths.len(), 3);
            assert_eq!(output_transition, OutputPathTransition::AbsentToDirectory);
        }
        other => panic!("hidden rename must remain inside the bounded contract: {other:?}"),
    }
    assert_eq!(done.publication_consistent_paths().unwrap().len(), 3);
}

#[test]
fn stderr_is_diagnostic_evidence_not_a_classification_input() {
    let fake = FakeAudit::new(PINNED.tool_id);
    let id = fake.identity();
    install_replay(&fake, AuditFormat::Json);
    fake.set("stderr.txt", "boris-content-audit: misleading prose\n");
    fake.set("exit-code.txt", "4");
    let ws = workspace();
    let done = run_at(&id, &ws, AuditFormat::Json, 4);
    assert_eq!(done.process_exit, AuditExit::ContractInputError);
    assert_eq!(done.stderr, "boris-content-audit: misleading prose\n");
    assert_eq!(done.artifacts, AuditArtifactEvidence::NotCompletionEvidence);
}
