//! Boot-time `CV_EDIT` regression: `--project` chooses the editor root,
//! never the process working directory. A child copy of this test binary
//! owns the process-wide args, environment, working directory, and editor
//! session; the parent only supplies the fixture and reads its verdict.

use std::process::Command;

const TEST: &str = "boot_time_editor_uses_the_project_flag_root_not_the_working_directory";
const CHILD: &str = "--editor-boot-child";
const PAGE: &str = "content/index.md";
const PROJECT_TEXT: &str = "bytes from the --project workspace\n";
const WORKING_DIR_TEXT: &str = "bytes from the process working directory\n";

#[test]
fn boot_time_editor_uses_the_project_flag_root_not_the_working_directory() {
    if std::env::args().any(|a| a == CHILD) {
        child();
        return;
    }
    parent();
}

fn parent() {
    let t = tempfile::tempdir().unwrap();
    let project = t.path().join("project");
    let working_dir = t.path().join("working-dir");
    let empty_bin = t.path().join("empty-bin");
    let config = t.path().join("config");
    for dir in [
        project.join("content"),
        working_dir.join("content"),
        empty_bin.clone(),
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(project.join(PAGE), PROJECT_TEXT).unwrap();
    std::fs::write(working_dir.join(PAGE), WORKING_DIR_TEXT).unwrap();

    let exe = std::env::current_exe().unwrap();
    let out = Command::new(exe)
        .arg(TEST)
        .arg("--exact")
        .arg("--nocapture")
        .arg("--")
        .arg(CHILD)
        .arg("--project")
        .arg(&project)
        .current_dir(&working_dir)
        .env("CV_EDIT", PAGE)
        .env("CV_CONFIG_DIR", &config)
        .env("CV_APP_DATA", t.path().join("app-data"))
        .env("PATH", &empty_bin)
        .env_remove("CV_PROJECT")
        .env_remove("CV_BORIS_BIN")
        .env_remove("CV_BORIS_SIBLING")
        .env_remove("CV_MIGRATION_LAB_BIN")
        .env_remove("CV_MIGRATION_LAB_SIBLING")
        .env_remove("CV_LOG")
        .env_remove("CV_LOG_FILE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "boot-time editor did not open the --project root\nstatus: {}\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn child() {
    let mut wb = cv_app::init();
    cv_app::native_boot(&mut wb);

    let companion = wb
        .windows
        .companions
        .iter()
        .any(|c| c.module == cv_widgets::editor::MODULE && c.key == PAGE);
    let session = cv_widgets::editor::host::session();
    let session = session.borrow();
    let text = session
        .find(PAGE)
        .and_then(|id| session.get(id))
        .map(|e| e.buffer.text());
    assert!(
        companion,
        "no editor companion for {PAGE}; status={}",
        wb.status
    );
    assert_eq!(
        text.as_deref(),
        Some(PROJECT_TEXT),
        "the editor must not open the working-directory decoy {WORKING_DIR_TEXT:?}"
    );
    println!("editor opened {PAGE} from the --project workspace");
}
