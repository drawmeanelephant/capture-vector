//! Adversarial probes for PR 406 workspace-instance ownership. These tests
//! intentionally assert the secure behavior; a failure is a demonstrated bug.
#![cfg(unix)]

mod common;

use cv_core::engine::EngineSource;
use cv_engine::content_audit::{self as engine, ContentAuditIdentity, PINNED};
use cv_model::command::ContentAuditJob;
use cv_model::module::Registry;
use cv_model::modules::audit::POLICY_PATH;
use cv_model::workbench::Workbench;
use cv_store::content_audit::{self as store, ExitClassification};
use cv_widgets::harness::Harness;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const FAKE: &str = include_str!("../../cv-engine/tests/fake-content-audit/boris-content-audit");
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

fn workspace(corpus: &str) -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap().join("workspace");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/corpus-src")
        .join(corpus);
    copy_tree(&fixture, &root);
    (t, root)
}

fn write_policy(root: &Path) {
    std::fs::create_dir_all(root.join(".cv")).unwrap();
    std::fs::write(
        root.join(POLICY_PATH),
        br#"{"schema_version":1,"eligible_collections":[],"poetry_collections":[]}"#,
    )
    .unwrap();
}

fn harness(root: &Path) -> Harness {
    let mut wb = Workbench::new(Registry::with_all());
    wb.session.workspace = Some(root.to_path_buf());
    Harness::new(wb)
}

fn job(root: &Path, run_id: &str) -> ContentAuditJob {
    let mut job = ContentAuditJob::new(run_id);
    job.workspace = root.to_path_buf();
    job
}

struct FakeAudit {
    dir: tempfile::TempDir,
    identity: ContentAuditIdentity,
}

impl FakeAudit {
    fn new_with_script(script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join(engine::exe_name());
        common::install_executable(&bin, script);
        std::fs::write(
            dir.path().join("version.txt"),
            format!("{}\n", PINNED.tool_id),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("build-info.txt"),
            format!(
                "{{\"format\":\"{}\",\"schemaVersion\":\"{}\",\"version\":\"{}\",\"vcsRevision\":\"{}\"}}\n",
                PINNED.build_info_format,
                PINNED.build_info_schema_version,
                PINNED.tool_id,
                PINNED.commit
            ),
        )
        .unwrap();
        let identity = engine::gate(EngineSource::EnvOverride, &bin, dir.path(), PINNED).unwrap();
        Self { dir, identity }
    }

    fn new() -> Self {
        Self::new_with_script(FAKE)
    }

    fn new_version_hold() -> Self {
        let script = FAKE.replace(
            "  --version|-V)\n    [ -f \"$D/version.txt\" ] && cat \"$D/version.txt\"",
            "  --version|-V)\n    if [ -f \"$D/hold-version\" ]; then\n      echo $$ > \"$D/version.pid\"\n      touch \"$D/version-started\"\n      while [ ! -f \"$D/release-version\" ]; do\n        sleep 0.05 2>/dev/null || sleep 1\n      done\n    fi\n    [ -f \"$D/version.txt\" ] && cat \"$D/version.txt\"",
        );
        assert!(
            script.contains("version-started"),
            "version gate hold injection failed"
        );
        Self::new_with_script(&script)
    }

    fn set(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        std::fs::write(self.dir.path().join(rel), bytes).unwrap();
    }

    fn replay(&self, case: &str) {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/captures/content-audit")
            .join(case)
            .join("out");
        copy_tree(&fixture, &self.dir.path().join("replay"));
    }
}

fn rows(h: &Harness, module: &str) -> Vec<String> {
    let Some(i) = h.state().registry.index_of(module) else {
        return Vec::new();
    };
    let module = h.state().registry.entry(i).unwrap().module();
    (0..module.list_len(None))
        .map(|index| module.row(None, index).title)
        .collect()
}

fn completed_success(root: &Path, run_id: &str) -> Option<store::RunRecord> {
    store::scan(root).ok()?.into_iter().find_map(|run| {
        if run.id != run_id {
            return None;
        }
        let rec = run.record.ok()?;
        rec.finished
            .as_ref()
            .is_some_and(|f| {
                matches!(
                    f.exit,
                    ExitClassification::CompletedNoSelectedFindings
                        | ExitClassification::CompletedWithSelectedFindings
                )
            })
            .then_some(rec)
    })
}

fn wait_for(path: &Path, what: &str) {
    for _ in 0..1_000 {
        if path.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("timed out waiting for {what} at {}", path.display());
}

struct EnvRestore {
    key: &'static str,
    old: Option<std::ffi::OsString>,
}

impl EnvRestore {
    fn set(key: &'static str, value: &Path) -> Self {
        let old = std::env::var_os(key);
        unsafe { std::env::set_var(key, value) };
        Self { key, old }
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        match &self.old {
            Some(v) => unsafe { std::env::set_var(self.key, v) },
            None => unsafe { std::env::remove_var(self.key) },
        }
    }
}

#[test]
fn deletion_recreation_during_discovery_cannot_produce_success_for_the_recreated_workspace() {
    let _serial = ENV_LOCK.lock().unwrap();
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let original_instance = cv_store::workspace_instance::ensure(&root).unwrap();
    let fake = FakeAudit::new_version_hold();
    fake.replay("policy-findings");
    fake.set("hold-version", "1\n");
    let _ = std::fs::remove_file(fake.dir.path().join("argv.log"));
    let _env = EnvRestore::set(engine::ENV_OVERRIDE, &fake.identity.path);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/corpus-src/happy");

    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    let worker =
        cv_app::content_audit::spawn_content_audit(h.state_mut(), job).expect("worker spawned");
    wait_for(
        &fake.dir.path().join("version-started"),
        "version gate start",
    );

    // Close the original workspace, replace its filesystem object, and reopen
    // the same spelling before the worker finishes binary discovery.
    h.state_mut().session.workspace = None;
    std::fs::remove_dir_all(&root).unwrap();
    copy_tree(&fixture, &root);
    write_policy(&root);
    h.state_mut().reset_project(Registry::with_all());
    h.state_mut().session.workspace = Some(root.clone());
    fake.set("release-version", "1\n");
    worker.join().unwrap();
    h.settle();

    let recreated_instance = cv_store::workspace_instance::read(&root).unwrap();
    assert_ne!(Some(original_instance), recreated_instance);
    let success = completed_success(&root, "content-audit-1");
    let audit_rows = rows(&h, cv_model::modules::audit::ID);
    let activity_rows = rows(&h, cv_model::modules::activity::ID);
    assert!(
        success.is_none(),
        "foreign recreated workspace received successful completion evidence: {success:?}; audit rows {audit_rows:?}; activity rows {activity_rows:?}; status {}",
        h.state().chrome.status
    );
    assert!(
        audit_rows.is_empty(),
        "foreign report merged into Audit rows: {audit_rows:?}"
    );
    assert!(
        !h.state().chrome.status.contains("no selected findings"),
        "foreign completion was disclosed as successful: {}",
        h.state().chrome.status
    );
}

#[test]
fn byte_restored_workspace_after_the_post_process_identity_check_cannot_receive_success() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    cv_store::workspace_instance::ensure(&root).unwrap();
    let fake = FakeAudit::new();
    fake.replay("policy-findings");

    // Make the post-exit artifact hashing/decoding window wide enough to
    // replace the workspace after the worker's single post-process identity
    // check. Trailing whitespace is valid JSON and does not alter the report.
    for name in ["report.json", "report.v2.json"] {
        let report = fake.dir.path().join("replay").join(name);
        let mut bytes = std::fs::read(&report).unwrap();
        bytes.extend(std::iter::repeat_n(b' ', 48 * 1024 * 1024));
        std::fs::write(&report, bytes).unwrap();
    }
    fake.set("hold-release", "1\n");

    let original_file_identity = cv_engine::file_identity::identity(&root);
    let original_lock_identity = cv_store::workspace_mutation::current_identity(&root).unwrap();
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    let worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        job,
        Some(fake.identity.clone()),
    )
    .expect("worker spawned");
    wait_for(&fake.dir.path().join("ready"), "audit output publication");

    // A user-level restore/copy of the workspace at this instant carries the
    // same minted token bytes but is a distinct filesystem lineage and lock
    // carrier. Capture Vector's own workspace-instance documentation says
    // this byte copy is not the same instance.
    let parent = root.parent().unwrap();
    let backup = parent.join("workspace-backup");
    let trash = parent.join("workspace-trash");
    copy_tree(&root, &backup);
    let stderr_evidence = root.join(".cv/content-audit/content-audit-1/stderr.log");
    let (renamed_tx, renamed_rx) = std::sync::mpsc::channel();
    let watcher_root = root.clone();
    let watcher_backup = backup.clone();
    let watcher_trash = trash.clone();
    let watcher = std::thread::spawn(move || {
        while !stderr_evidence.exists() {
            std::thread::yield_now();
        }
        std::fs::rename(&watcher_root, &watcher_trash).unwrap();
        std::fs::rename(&watcher_backup, &watcher_root).unwrap();
        renamed_tx.send(()).unwrap();
    });
    fake.set("release", "1\n");
    renamed_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("workspace replacement after stderr evidence timed out");
    watcher.join().unwrap();
    worker.join().unwrap();
    h.settle();

    assert_ne!(
        original_file_identity,
        cv_engine::file_identity::identity(&root),
        "the replacement must be a distinct workspace directory object"
    );
    assert_ne!(
        original_lock_identity,
        cv_store::workspace_mutation::current_identity(&root).unwrap(),
        "the replacement must be a distinct mutation-lock carrier"
    );
    let success = completed_success(&root, "content-audit-1");
    let audit_rows = rows(&h, cv_model::modules::audit::ID);
    let activity_rows = rows(&h, cv_model::modules::activity::ID);
    assert!(
        success.is_none(),
        "byte-restored foreign workspace received successful completion evidence: {success:?}; audit rows {audit_rows:?}; activity rows {activity_rows:?}; status {}",
        h.state().chrome.status
    );
    assert!(
        audit_rows.is_empty(),
        "foreign report merged into Audit rows: {audit_rows:?}"
    );
}

#[test]
fn pre_cancelled_discovery_never_spawns_the_version_probe_or_claims_evidence() {
    let _serial = ENV_LOCK.lock().unwrap();
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new_version_hold();
    fake.set("hold-version", "1\n");
    let _ = std::fs::remove_file(fake.dir.path().join("argv.log"));
    let _env = EnvRestore::set(engine::ENV_OVERRIDE, &fake.identity.path);
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    job.cancel.cancel();

    let worker =
        cv_app::content_audit::spawn_content_audit(h.state_mut(), job).expect("worker spawned");
    worker.join().unwrap();
    h.settle();

    assert!(
        !fake.dir.path().join("argv.log").exists(),
        "pre-cancelled discovery still spawned the audit binary: {}",
        std::fs::read_to_string(fake.dir.path().join("argv.log")).unwrap_or_default()
    );
    assert!(
        !root.join(".cv/content-audit/content-audit-1").exists(),
        "pre-cancelled discovery claimed run evidence"
    );
    let activity_rows = rows(&h, cv_model::modules::activity::ID);
    assert!(
        activity_rows.iter().any(|r| r.contains("Cancelled")),
        "cancellation was not the terminal Activity evidence: {activity_rows:?}; status {}",
        h.state().chrome.status
    );
}

#[test]
fn cancellation_during_version_gating_kills_the_probe_before_claiming_evidence() {
    let _serial = ENV_LOCK.lock().unwrap();
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new_version_hold();
    fake.set("hold-version", "1\n");
    let _ = std::fs::remove_file(fake.dir.path().join("argv.log"));
    let _env = EnvRestore::set(engine::ENV_OVERRIDE, &fake.identity.path);
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    let cancel = job.cancel.clone();

    let worker =
        cv_app::content_audit::spawn_content_audit(h.state_mut(), job).expect("worker spawned");
    wait_for(
        &fake.dir.path().join("version-started"),
        "version probe start",
    );
    cancel.cancel();
    for _ in 0..500 {
        if worker.is_finished() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        worker.is_finished(),
        "cancelled version-gate worker did not finish within five seconds"
    );
    worker.join().unwrap();
    h.settle();

    let pid = std::fs::read_to_string(fake.dir.path().join("version.pid")).unwrap();
    let alive = std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .status()
        .is_ok_and(|s| s.success());
    assert!(
        !alive,
        "cancelled version probe process {pid} is still alive"
    );
    assert!(
        !root.join(".cv/content-audit/content-audit-1").exists(),
        "cancellation during discovery claimed run evidence"
    );
    let activity_rows = rows(&h, cv_model::modules::activity::ID);
    assert!(
        activity_rows.iter().any(|r| r.contains("Cancelled")),
        "cancellation was not the terminal Activity evidence: {activity_rows:?}; status {}",
        h.state().chrome.status
    );
}
