mod support;

use cv_core::engine::Verb;
use cv_publish::preflight::site_dir;
use cv_publish::secrets::NoSecrets;
use cv_publish::{PreflightOutcome, PreflightRequest, PublishError, Publisher, TargetConfig};
use std::path::Path;
use support::*;

// ── named publication-profile preflight ──────────────────────────────

fn copy_happy_profile(root: &Path) {
    std::fs::write(
        root.join("boris.json"),
        std::fs::read(cv_fixtures::corpus("happy").corpus_src("boris.json")).unwrap(),
    )
    .unwrap();
}

fn profile_cfg() -> TargetConfig {
    let mut cfg = cfg();
    cfg.profile = Some("boris.json".into());
    cfg
}

#[test]
fn profile_preflight_uses_boris_plan_and_seals_the_selected_public_target() {
    let dir = tempfile::tempdir().unwrap();
    copy_happy_profile(dir.path());
    let eng = FakeEngine::new(dir.path());
    let rules = Rules::ok();
    let cfg = profile_cfg();
    let mut p = Publisher::open(dir.path(), &eng, &CLOCK, &NoSecrets)
        .unwrap()
        .with_adapter(flaky(dir.path()));
    let run = granted(
        p.preflight(
            &PreflightRequest {
                config: cfg.clone(),
            },
            &rules,
            &mut ids("run"),
        )
        .unwrap(),
    );

    let argv: Vec<Vec<String>> = eng
        .verbs()
        .iter()
        .filter_map(|v| match v {
            Verb::Custom { args, .. } => Some(args.clone()),
            _ => None,
        })
        .collect();
    let site = site_dir(&run).unwrap();
    let ir = cv_publish::preflight::ir_dir(&run).unwrap();
    assert_eq!(
        argv,
        [
            vec!["--profile", "boris.json", "--html-dir", site.as_str()],
            vec![
                "--input",
                "content",
                "--target",
                &format!("public={site}"),
                "--theme",
                "themes/boris"
            ],
            vec![
                "--input",
                "content",
                "--target",
                &format!("public={site}"),
                "--theme",
                "themes/boris"
            ],
            vec!["--input", "content"],
            vec!["verify", "--html-dir", site.as_str()],
            vec!["--out", ir.as_str(), "--input", "content"],
        ]
        .iter()
        .map(|v| v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        .collect::<Vec<_>>()
    );

    let plan_evidence = dir
        .path()
        .join(cv_publish::preflight::publication_plan_file(&run).unwrap());
    let decoded = cv_contracts::publication_plan::decode_publication_plan(
        &std::fs::read(plan_evidence).unwrap(),
    )
    .unwrap();
    assert_eq!(decoded.targets[0].name, "public");
    assert_eq!(decoded.targets[0].output, site);
    let artifacts: serde_json::Value = serde_json::from_slice(
        &std::fs::read(
            dir.path()
                .join(site_dir(&run).unwrap())
                .join("_boris/proof/artifacts.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(artifacts["target"], "public");
    let view = p.run(&run).unwrap();
    assert_eq!(
        view.plan.as_ref().unwrap()["proof_target"],
        serde_json::json!("public")
    );
}

#[test]
fn profile_preflight_cannot_seal_ordinary_default_or_watch_bytes() {
    let dir = tempfile::tempdir().unwrap();
    copy_happy_profile(dir.path());
    let mut eng = FakeEngine::new(dir.path());
    eng.proof_target = Some("default".into());
    let rules = Rules::ok();
    let mut p = Publisher::open(dir.path(), &eng, &CLOCK, &NoSecrets).unwrap();
    let outcome = p
        .preflight(
            &PreflightRequest {
                config: profile_cfg(),
            },
            &rules,
            &mut ids("run"),
        )
        .unwrap();
    let PreflightOutcome::Blocked { blocks, .. } = outcome else {
        panic!("ordinary default-target bytes were granted")
    };
    assert!(
        blocks
            .iter()
            .any(|b| b.contains("proof artifacts: target default is not public")),
        "{blocks:?}"
    );
}

#[test]
fn mutating_the_profile_after_approval_breaks_the_target_config_seal() {
    let dir = tempfile::tempdir().unwrap();
    copy_happy_profile(dir.path());
    let eng = FakeEngine::new(dir.path());
    let rules = Rules::ok();
    let cfg = profile_cfg();
    let mut p = Publisher::open(dir.path(), &eng, &CLOCK, &NoSecrets)
        .unwrap()
        .with_adapter(flaky(dir.path()));
    let run = granted(
        p.preflight(
            &PreflightRequest {
                config: cfg.clone(),
            },
            &rules,
            &mut ids("run"),
        )
        .unwrap(),
    );
    p.approve(&run, "tester").unwrap();
    let mut profile = std::fs::read(dir.path().join("boris.json")).unwrap();
    profile.extend_from_slice(b"\n");
    std::fs::write(dir.path().join("boris.json"), profile).unwrap();
    let err = p.publish(&run, &cfg, &rules).unwrap_err();
    let PublishError::SealBroken(broken) = err else {
        panic!("expected target_cfg seal failure, got {err:?}")
    };
    assert_eq!(broken, vec!["target_cfg"]);
}
