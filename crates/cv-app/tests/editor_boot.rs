//! Boot-time `CV_EDIT` regression: `--project` chooses the editor root,
//! never the process working directory. One test per binary: it points
//! `CV_EDIT` and the config/app-data isolation at a temp fixture before
//! anything reads the environment, matching the `dialog_secret` pattern.

const PAGE: &str = "content/index.md";
const PROJECT_TEXT: &str = "bytes from the --project workspace\n";

#[test]
fn boot_time_editor_uses_the_project_flag_root_not_the_working_directory() {
    let t = tempfile::tempdir().unwrap();
    let project = t.path().join("project");
    let empty_bin = t.path().join("empty-bin");
    std::fs::create_dir_all(project.join("content")).unwrap();
    std::fs::create_dir_all(&empty_bin).unwrap();
    std::fs::write(project.join(PAGE), PROJECT_TEXT).unwrap();

    // SAFETY: the only test in this binary, before any thread reads the env.
    // `CV_PROJECT` must stay unset so the `--project` flag chain is the only
    // root evidence; the empty PATH and removed locator overrides keep a real
    // boris out of this regression — engine absence is disclosed, not fatal.
    unsafe {
        std::env::set_var("CV_EDIT", PAGE);
        std::env::remove_var("CV_PROJECT");
        std::env::set_var("CV_CONFIG_DIR", t.path().join("config"));
        std::env::set_var("CV_APP_DATA", t.path().join("app-data"));
        std::env::set_var("PATH", &empty_bin);
        std::env::remove_var("CV_BORIS_BIN");
        std::env::remove_var("CV_BORIS_SIBLING");
    }

    let mut wb = cv_app::init();
    cv_app::native_boot_from(
        &mut wb,
        [
            "cv-app".to_string(),
            "--project".to_string(),
            project.display().to_string(),
        ],
    );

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
        wb.chrome.status
    );
    assert_eq!(
        text.as_deref(),
        Some(PROJECT_TEXT),
        "the editor must open {PAGE} from the --project workspace, not the process working directory"
    );
}
