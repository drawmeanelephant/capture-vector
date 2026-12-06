//! Live checks against a REAL pinned `boris-content-audit`. Ignored by
//! default; run with
//! `CV_CONTENT_AUDIT_BIN=/path/to/boris-content-audit cargo test -p cv-engine --test content_audit_live -- --ignored`.
//! Unix-only because upstream acquisition is proven on macOS/Linux; this
//! test makes no Windows runtime claim.
#![cfg(unix)]

use cv_engine::content_audit::{
    self, AuditArtifactEvidence, AuditExit, AuditFormat, AuditMode, AuditRun, FailOn,
    OutputPathTransition, PINNED, PageFamily,
};
use cv_engine::proc::CancelToken;
use std::path::PathBuf;

#[test]
#[ignore = "needs the pinned audit via CV_CONTENT_AUDIT_BIN or PATH"]
fn live_pinned_consecutive_publications_are_publication_consistent() {
    let cwd = std::env::temp_dir();
    let audit = content_audit::locate(&content_audit::locator_from_env(&cwd), &cwd, PINNED)
        .expect("pinned boris-content-audit");
    let tmp = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let root = base.join("workspace");
    std::fs::create_dir_all(root.join("content")).unwrap();
    let out = root.join("audit-out");

    let mut transitions = Vec::new();
    for attempt in 0..2 {
        let run = AuditRun {
            mode: AuditMode::Poetry,
            root: root.clone(),
            content_root: PathBuf::from("content"),
            out: out.clone(),
            policy: None,
            previous_report: None,
            rule_pack: None,
            previous_findings: None,
            collections: Vec::new(),
            format: AuditFormat::Json,
            fail_on: FailOn::None,
            quiet: true,
            revision: None,
            page_family: PageFamily::Markdown,
        };
        let done = content_audit::run(&audit, &run, &CancelToken::new()).unwrap();
        assert_eq!(
            done.process_exit,
            AuditExit::CompletedNoSelectedFindings,
            "attempt {attempt}: {}",
            done.stderr
        );
        match done.artifacts {
            AuditArtifactEvidence::ConsistentWithPinnedPublication {
                ref paths,
                output_transition,
            } => {
                assert_eq!(paths.len(), 3, "attempt {attempt}: {paths:?}");
                transitions.push(output_transition);
            }
            other => panic!("attempt {attempt} was not publication-consistent: {other:?}"),
        }
        assert_eq!(
            done.publication_consistent_paths().unwrap().len(),
            3,
            "attempt {attempt}"
        );
    }
    assert_eq!(
        transitions,
        vec![
            OutputPathTransition::AbsentToDirectory,
            OutputPathTransition::DirectoryIdentityChanged,
        ]
    );
}
