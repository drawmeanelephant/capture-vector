mod support;

use cv_core::engine::Verb;
use cv_core::id::StableId;
use cv_core::publish::{RunState, RunStatus};
use cv_publish::adapters::{
    COPY_TO_FOLDER, CopyToFolder, Delivered, Delivery, DeliveryAdapter, HTTP_POST, HttpPost,
    HttpTransport, NOSTR_NIP23, NostrArtifactChain, TransportFailure,
};
use cv_publish::plan::{PlanFile, SealedPlan};
use cv_publish::preflight::run_dir;
use cv_publish::secrets::{MockKeychain, NoSecrets, Secret, SecretBackend, StdinSecret};
use cv_publish::{Observation, PreflightRequest, Publisher, Target, TargetConfig};
use std::cell::RefCell;
use std::path::Path;
use support::*;

// ── adapters ─────────────────────────────────────────────────────────

#[test]
fn nostr_delivery_uses_the_native_plan_sign_publish_artifact_chain() {
    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dst = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &dst);
            } else {
                std::fs::copy(entry.path(), dst).unwrap();
            }
        }
    }

    const KEY: &str = "b7e151628aed2a6abf7158809cf4f3c762e7160f38b4da56a784d9045190cfef";
    let dir = tempfile::tempdir().unwrap();
    copy_dir(
        &cv_fixtures::fixtures_root().join("corpus-src/nostr"),
        dir.path(),
    );
    let mut eng = FakeEngine::new(dir.path());
    eng.nostr = true;
    let rules = Rules::ok();
    let config = TargetConfig::new(
        Target::NostrNip23,
        "boris.json",
        "",
        NOSTR_NIP23,
        "configured relays",
    );
    let secrets = MockKeychain::default().with("nostr-nsec", KEY);
    let mut p = Publisher::open(dir.path(), &eng, &CLOCK, &secrets)
        .unwrap()
        .with_adapter(NostrArtifactChain);
    let run = granted(
        p.preflight(
            &PreflightRequest {
                config: config.clone(),
            },
            &rules,
            &mut ids("run"),
        )
        .unwrap(),
    );
    let run_dir = dir.path().join(run_dir(&run).unwrap());
    let unsigned_before = std::fs::read(run_dir.join("nostr-plan.json")).unwrap();
    assert_eq!(
        unsigned_before,
        std::fs::read(cv_fixtures::fixtures_root().join("captures/nostr/plan.json")).unwrap(),
        "preflight seals Boris's exact unsigned artifact bytes"
    );

    p.approve(&run, "tester").unwrap();
    let state = p.publish(&run, &config, &rules).unwrap();
    assert_eq!(state, RunState::Complete(RunStatus::Failed));
    assert_eq!(
        std::fs::read(run_dir.join("nostr-plan.json")).unwrap(),
        unsigned_before,
        "publish left the sealed unsigned input unchanged"
    );
    assert_eq!(
        std::fs::read(run_dir.join("nostr-bundle.json")).unwrap(),
        std::fs::read(cv_fixtures::fixtures_root().join("captures/nostr/signed-bundle.json"))
            .unwrap()
    );
    assert_eq!(
        std::fs::read(run_dir.join("nostr-publish-report.json")).unwrap(),
        std::fs::read(cv_fixtures::fixtures_root().join("captures/nostr/publish-report.json"))
            .unwrap()
    );
    assert!(
        !eng.verbs().iter().any(|v| matches!(
            v,
            Verb::Custom { name, .. } if name == "publish"
        )),
        "the invalid generic publish verb is never constructed: {:?}",
        eng.verbs()
    );
    let publish = eng
        .verbs()
        .into_iter()
        .find_map(|v| match v {
            Verb::Custom { name, args }
                if name == "nostr" && args.first().is_some_and(|a| a == "publish") =>
            {
                Some(args)
            }
            _ => None,
        })
        .expect("native nostr publish verb");
    assert!(publish.iter().any(|a| a == "--plan"));
    assert!(publish.iter().any(|a| a == "--bundle"));
    assert!(!publish.iter().any(|a| a == "--target"));
    let journal = std::fs::read(dir.path().join(".cv/ledger/ledger.jsonl")).unwrap();
    assert!(!journal.windows(KEY.len()).any(|w| w == KEY.as_bytes()));
    assert!(
        p.run(&run).unwrap().exports.is_none(),
        "record targets ship no site exports"
    );
}

#[test]
fn nostr_publish_failure_before_process_start_is_not_unknown_contact() {
    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dst = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &dst);
            } else {
                std::fs::copy(entry.path(), dst).unwrap();
            }
        }
    }

    const KEY: &str = "b7e151628aed2a6abf7158809cf4f3c762e7160f38b4da56a784d9045190cfef";
    let dir = tempfile::tempdir().unwrap();
    copy_dir(
        &cv_fixtures::fixtures_root().join("corpus-src/nostr"),
        dir.path(),
    );
    let mut eng = FakeEngine::new(dir.path());
    eng.nostr = true;
    let rules = Rules::ok();
    let config = TargetConfig::new(
        Target::NostrNip23,
        "boris.json",
        "",
        NOSTR_NIP23,
        "configured relays",
    );
    let secrets = MockKeychain::default().with("nostr-nsec", KEY);
    let mut p = Publisher::open(dir.path(), &eng, &CLOCK, &secrets)
        .unwrap()
        .with_adapter(NostrArtifactChain);
    let run = granted(
        p.preflight(
            &PreflightRequest {
                config: config.clone(),
            },
            &rules,
            &mut ids("run"),
        )
        .unwrap(),
    );
    p.approve(&run, "tester").unwrap();
    eng.fail_run_before_start
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let state = p.publish(&run, &config, &rules).unwrap();
    assert_eq!(state, RunState::Complete(RunStatus::Failed));
    assert!(
        !p.run(&run).unwrap().delivery_contact_uncertain(),
        "a failure before child creation is not uncertain relay contact"
    );
}

struct MockHttp {
    status: u16,
    seen: RefCell<Vec<(String, Option<String>, String)>>,
}

impl HttpTransport for &MockHttp {
    fn post(
        &self,
        url: &str,
        auth_header: Option<(&'static str, &Secret)>,
        _: &str,
        body: &[u8],
    ) -> Result<u16, TransportFailure> {
        self.seen.borrow_mut().push((
            url.into(),
            auth_header.map(|(n, s)| format!("{n}: {}", s.expose())),
            String::from_utf8(body.to_vec()).unwrap(),
        ));
        Ok(self.status)
    }
}

fn http_run(status: u16, keychain: &MockKeychain) -> (tempfile::TempDir, MockHttp, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let http = MockHttp {
        status,
        seen: RefCell::new(vec![]),
    };
    let mut trail = Vec::new();
    {
        let eng = FakeEngine::new(dir.path());
        let rules = Rules::ok();
        let mut c = TargetConfig::default_html(
            Target::GithubPages,
            "https://example.test/",
            HTTP_POST,
            "https://indexnow.test/ping",
        );
        c.exports.clear();
        let mut p = Publisher::open(dir.path(), &eng, &CLOCK, keychain)
            .unwrap()
            .with_adapter(HttpPost {
                transport: &http,
                secret: Some("indexnow-key".into()),
            });
        let run = granted(
            p.preflight(
                &PreflightRequest { config: c.clone() },
                &rules,
                &mut ids("run"),
            )
            .unwrap(),
        );
        p.approve(&run, "tester").unwrap();
        let st = p.publish(&run, &c, &rules);
        trail.push(format!("{st:?}"));
        if st.as_ref().is_ok_and(|s| *s == RunState::Submitted) {
            let r = p
                .reconcile(&run, Observation::Delivered(RunStatus::Complete), "tester")
                .unwrap();
            trail.push(format!("{r:?}"));
        }
        trail.push(format!("{:?}", p.take_events()));
        trail.push(format!("{:?}", p.runs()));
        trail.extend(eng.verbs().iter().map(|v| format!("{v:?}")));
    }
    (dir, http, trail)
}

#[test]
fn http_post_maps_status_to_state() {
    let kc = MockKeychain::default().with("indexnow-key", "k");
    let (_d, http, trail) = http_run(202, &kc);
    assert!(trail[0].contains("Submitted"));
    assert!(trail[1].contains("Complete(Complete)"));
    let (url, _, body) = &http.seen.borrow()[0];
    assert_eq!(url, "https://indexnow.test/ping");
    assert!(body.contains("https://example.test/guides/a.html"));
    assert!(body.contains(r#""host":"example.test""#));
    assert!(http_run(403, &kc).2[0].contains("Complete(Failed)"));
    assert!(http_run(503, &kc).2[0].contains("Unknown"));
    // Missing secret refuses before contact.
    let (_d, http, trail) = http_run(200, &MockKeychain::default());
    assert!(trail[0].contains("Complete(Failed)"));
    assert!(http.seen.borrow().is_empty());
}

// ── secrets ──────────────────────────────────────────────────────────

const CANARY: &str = "CANARY-7f3a9c-do-not-log";

#[test]
fn secret_canary_never_reaches_logs_events_or_ledger() {
    let kc = MockKeychain::default().with("indexnow-key", CANARY);
    let (dir, http, trail) = http_run(200, &kc);
    // It *was* delivered to the transport boundary as a named header…
    let auth = http.seen.borrow()[0].1.clone().unwrap();
    assert!(
        auth.starts_with("Authorization: "),
        "auth is a header: {auth}"
    );
    assert!(auth.contains(CANARY));
    assert!(!http.seen.borrow()[0].2.contains(CANARY), "not in the body");
    // …and nowhere else: events, run views, engine argv, every file on disk.
    for t in &trail {
        assert!(!t.contains(CANARY), "leaked: {t}");
    }
    fn scan(p: &Path) {
        for e in std::fs::read_dir(p).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                scan(&p);
            } else {
                let b = std::fs::read(&p).unwrap();
                assert!(
                    !b.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
                    "canary persisted in {p:?}"
                );
            }
        }
    }
    scan(dir.path());
    assert_eq!(
        format!("{:?}", kc.get("indexnow-key").unwrap()),
        "Secret(<redacted>)"
    );
}

#[test]
fn stdin_channel_reads_once() {
    let s = StdinSecret::new("nostr-nsec", std::io::Cursor::new(format!("{CANARY}\n")));
    assert!(s.get("other").is_err());
    assert_eq!(s.get("nostr-nsec").unwrap().expose(), CANARY);
    assert!(s.get("nostr-nsec").is_err(), "consumed");
}

#[test]
fn copy_to_folder_never_clobbers_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    // Siblings that a naive `with_extension("cv-tmp")` would overwrite.
    std::fs::write(dest.join("index.cv-tmp"), b"keep me").unwrap();
    std::fs::write(dest.join("index.css"), b"keep me too").unwrap();
    let files = vec![(
        PlanFile {
            kind: None,
            advertised: None,
            path: "index.html".into(),
            bytes: 2,
            sha256: cv_publish::plan::sha256(b"hi"),
        },
        b"hi".to_vec(),
    )];
    let c = TargetConfig::new(
        Target::StaticDist,
        "p",
        "https://example.test/",
        COPY_TO_FOLDER,
        "out",
    );
    let plan = SealedPlan {
        target: "static-dist".into(),
        adapter: COPY_TO_FOLDER.into(),
        destination: c.destination.clone(),
        site: "site".into(),
        proof_target: None,
        files: vec![files[0].0.clone()],
        nostr: None,
    };
    let eng = FakeEngine::new(dir.path());
    let run = StableId("run-x".into());
    let out = CopyToFolder::new(dir.path()).deliver(&Delivery {
        run: &run,
        plan: &plan,
        files: &files,
        site: dir.path(),
        config: &c,
        secrets: &NoSecrets,
        engine: &eng,
    });
    assert_eq!(out.unwrap(), Delivered::Complete(RunStatus::Complete));
    assert_eq!(std::fs::read(dest.join("index.html")).unwrap(), b"hi");
    assert_eq!(
        std::fs::read(dest.join("index.cv-tmp")).unwrap(),
        b"keep me"
    );
    assert_eq!(
        std::fs::read(dest.join("index.css")).unwrap(),
        b"keep me too"
    );
    assert_eq!(
        std::fs::read_dir(&dest).unwrap().count(),
        3,
        "no staging leftovers"
    );
}

#[test]
fn copy_to_folder_accepts_names_at_the_length_limit() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out");
    // Near the common 255-byte component limit: staging must not add to it.
    let name = format!("{}.html", "a".repeat(245));
    let files = vec![(
        PlanFile {
            kind: None,
            advertised: None,
            path: name.clone(),
            bytes: 2,
            sha256: cv_publish::plan::sha256(b"hi"),
        },
        b"hi".to_vec(),
    )];
    let c = TargetConfig::new(
        Target::StaticDist,
        "p",
        "https://example.test/",
        COPY_TO_FOLDER,
        "out",
    );
    let plan = SealedPlan {
        target: "static-dist".into(),
        adapter: COPY_TO_FOLDER.into(),
        destination: c.destination.clone(),
        site: "site".into(),
        proof_target: None,
        files: vec![files[0].0.clone()],
        nostr: None,
    };
    let eng = FakeEngine::new(dir.path());
    let run = StableId("run-with-a-long-identifier-0000000000".into());
    let out = CopyToFolder::new(dir.path()).deliver(&Delivery {
        run: &run,
        plan: &plan,
        files: &files,
        site: dir.path(),
        config: &c,
        secrets: &NoSecrets,
        engine: &eng,
    });
    assert_eq!(out.unwrap(), Delivered::Complete(RunStatus::Complete));
    assert_eq!(std::fs::read(dest.join(&name)).unwrap(), b"hi");
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1);
}

#[test]
fn copy_to_folder_refuses_absolute_destinations_before_contact() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out");
    let eng = FakeEngine::new(dir.path());
    let mut config = cfg();
    config.destination = dest.to_str().unwrap().into();
    let adapter = CopyToFolder::new(dir.path());
    let plan = SealedPlan {
        target: "static-dist".into(),
        adapter: COPY_TO_FOLDER.into(),
        destination: config.destination.clone(),
        site: "site".into(),
        proof_target: None,
        files: vec![],
        nostr: None,
    };
    let result = adapter.deliver(&Delivery {
        run: &StableId("run".into()),
        plan: &plan,
        files: &[],
        site: dir.path(),
        config: &config,
        secrets: &NoSecrets,
        engine: &eng,
    });
    assert!(!result.unwrap_err().contacted);
    assert!(adapter.read_back(&config, "index.html").is_none());
    assert!(adapter.probe(&plan, &config).is_none());
    assert!(!dest.exists());
}
