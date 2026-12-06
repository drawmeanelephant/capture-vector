//! Live regression for the workspace-open and palette routes with a real Boris starter.

use cv_app::{WorkspaceEnv, open_workspace};
use cv_core::engine::{CancelToken, ExitClass};
use cv_engine::EngineConfig;
use cv_engine::init::Initializer;
use cv_model::workbench::Workbench;
use std::time::{Duration, Instant};

#[test]
#[ignore = "needs a real pinned boris via CV_BORIS_BIN"]
fn blog_starter_opens_builds_and_validates_from_the_palette() {
    let parent = tempfile::tempdir().unwrap();
    let cfg = EngineConfig::new(parent.path());
    let init = Initializer::locate(&cfg.locator, parent.path(), cfg.pin).unwrap();
    let root = parent.path().join("blog");
    let init = init.create(&root, "blog", &CancelToken::new()).unwrap();
    assert_eq!(init.output.outcome.class(), Some(ExitClass::Ok));

    let mut wb = cv_app::init();
    let boot = open_workspace(
        &mut wb,
        root.clone(),
        &WorkspaceEnv {
            locator: Some(cfg.locator),
            lab_locator: Some(Default::default()),
            content_audit_locator: None,
            oliver_locator: None,
            recent_file: Some(parent.path().join("recent.json")),
        },
    );
    boot.expect("workspace boot starts").join().unwrap();
    let output = root.join("dist/_boris/proof/artifacts.json");
    wait_for(&mut wb, |wb| {
        output.is_file()
            && wb
                .commands()
                .iter()
                .any(|cmd| cmd.id == "engine.build" && cmd.disabled.is_none())
    });

    wb.run_command("engine.validate");
    wait_for(&mut wb, |wb| wb.chrome.status == "Validation passed");

    // Require new output after the palette command takes the watch seat.
    std::fs::remove_file(&output).unwrap();
    wb.run_command("engine.build");
    wait_for(&mut wb, |wb| {
        wb.chrome.status == "Site build finished" && output.is_file()
    });
}

fn wait_for(wb: &mut Workbench, ready: impl Fn(&Workbench) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        wb.drain();
        if ready(wb) {
            return;
        }
        assert!(Instant::now() < deadline, "{}", wb.chrome.status);
        std::thread::sleep(Duration::from_millis(10));
    }
}
