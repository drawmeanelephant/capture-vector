//! Manifest integrity + stub conformance scaffold.
//! The `Stub ≡ Process` suite lives here; L1 fills the ProcessEngine side.

use cv_core::engine::{Engine, Verb};
use cv_core::events::engine::EngineEvent;
use cv_core::store::{Namespace, Predicate, Store};
use cv_fixtures::{Corpus, Manifest, StubEngine, StubStore, corpora, corpus, fixtures_root};

fn lab_pin_table(zig_series: Option<&str>, zig_version: &str) -> String {
    let zig_series = zig_series
        .map(|series| format!("zig_series = \"{series}\"\n"))
        .unwrap_or_default();
    format!(
        r#"repo = "https://github.com/drawmeanelephant/boris-migration-lab"
commit = "ab941b61e77fcf68ea53bd938e7de1a48bef2f28"
tool_id = "boris-migration-lab/0.8.1"
{zig_series}zig_version = "{zig_version}"
"#
    )
}

fn manifest_with_lab(lab_table: &str) -> String {
    format!(
        r#"schema_version = 1
engine_version = "boris/2026.11.0"
capture_command = "test"
captured = "2026-11-28T00:00:00Z"

[migration_lab]
{lab_table}
"#
    )
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic".to_string()
    }
}

fn parse_migration_lab(lab_table: &str) -> Result<cv_fixtures::manifest::MigrationLabPin, String> {
    let raw = manifest_with_lab(lab_table);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Manifest::parse(&raw)))
        .map(|manifest| manifest.migration_lab.expect("[migration_lab]"))
        .map_err(panic_message)
}

fn content_audit_pin_table(zig_series: Option<&str>, zig_version: &str) -> String {
    let zig_series = zig_series
        .map(|series| format!("zig_series = \"{series}\"\n"))
        .unwrap_or_default();
    format!(
        r#"repo = "https://github.com/drawmeanelephant/boris-content-audit"
commit = "9dfec1a9cf3d359c83ef24306ffe40cc7a29a216"
tool_id = "boris-content-audit/0.2.0"
implementation_version = "0.2.0"
build_info_format = "boris-content-audit-build-info"
build_info_schema_version = "1"
boris_grammar_pin = "v2026.11.0"
{zig_series}zig_version = "{zig_version}"
"#
    )
}

fn parse_content_audit(
    audit_table: &str,
) -> Result<cv_fixtures::manifest::ContentAuditPin, String> {
    let raw = format!(
        r#"schema_version = 1
engine_version = "boris/2026.11.0"
capture_command = "test"
captured = "2026-11-28T00:00:00Z"

[content_audit]
{audit_table}
"#
    );
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Manifest::parse(&raw)))
        .map(|manifest| manifest.content_audit.expect("[content_audit]"))
        .map_err(panic_message)
}

#[test]
fn schema_one_migration_lab_without_zig_series_derives_it_from_zig_version() {
    let pin = parse_migration_lab(&lab_pin_table(None, "0.17.1")).unwrap();
    assert_eq!(pin.zig_series, "0.17");
    assert_eq!(pin.zig_version, "0.17.1");
}

#[test]
fn schema_one_migration_lab_accepts_a_matching_zig_series() {
    let pin = parse_migration_lab(&lab_pin_table(Some("0.17"), "0.17.1")).unwrap();
    assert_eq!(pin.zig_series, "0.17");
    assert_eq!(pin.zig_version, "0.17.1");
}

#[test]
fn schema_one_migration_lab_rejects_a_zig_series_outside_zig_version() {
    let err = parse_migration_lab(&lab_pin_table(Some("0.16"), "0.17.1")).unwrap_err();
    assert!(err.contains("`zig_series`"), "{err}");
    assert!(err.contains("does not match"), "{err}");
    assert!(err.contains("0.16"), "{err}");
    assert!(err.contains("0.17.1"), "{err}");
}

#[test]
fn schema_one_migration_lab_rejects_malformed_zig_series_values() {
    for series in ["0.17.1", "0.17 ", "00.17", "0.17-rc.1"] {
        let err = parse_migration_lab(&lab_pin_table(Some(series), "0.17.1")).unwrap_err();
        assert!(err.contains("`zig_series`"), "{series}: {err}");
        assert!(err.contains("not a major.minor series"), "{series}: {err}");
        assert!(err.contains(series), "{series}: {err}");
    }
}

#[test]
fn schema_one_migration_lab_rejects_malformed_zig_versions() {
    for version in [
        "0.17.1-rc.1",
        "0.17.1+build.5",
        "0.17",
        "0.17.x",
        "0.17.01",
        "0.17.1 ",
    ] {
        let err = parse_migration_lab(&lab_pin_table(None, version)).unwrap_err();
        assert!(err.contains("`zig_version`"), "{version}: {err}");
        assert!(err.contains("not a release semver"), "{version}: {err}");
        assert!(err.contains(version), "{version}: {err}");
    }
}

#[test]
fn schema_one_content_audit_without_zig_series_derives_it_from_zig_version() {
    let pin = parse_content_audit(&content_audit_pin_table(None, "0.17.1")).unwrap();
    assert_eq!(pin.zig_series, "0.17");
    assert_eq!(pin.zig_version, "0.17.1");
}

#[test]
fn schema_one_content_audit_rejects_a_tool_id_that_disagrees_with_implementation_version() {
    let table = content_audit_pin_table(Some("0.17"), "0.17.1").replace(
        "implementation_version = \"0.2.0\"",
        "implementation_version = \"0.2.1\"",
    );
    let err = parse_content_audit(&table).unwrap_err();
    assert!(err.contains("[content_audit]"), "{err}");
    assert!(err.contains("`tool_id`"), "{err}");
    assert!(err.contains("does not match"), "{err}");
    assert!(err.contains("0.2.1"), "{err}");
}

#[test]
fn schema_one_migration_lab_rejects_commit_refs_that_are_not_full_lowercase_40hex() {
    let good = "ab941b61e77fcf68ea53bd938e7de1a48bef2f28";
    for bad in [
        "main".to_string(),
        good.to_uppercase(),
        good[..39].to_string(),
        format!("{good}0"),
        "g".repeat(40),
    ] {
        let table = lab_pin_table(Some("0.17"), "0.17.1").replace(
            &format!("commit = \"{good}\""),
            &format!("commit = \"{bad}\""),
        );
        let err = parse_migration_lab(&table).unwrap_err();
        assert!(err.contains("[migration_lab]"), "{bad}: {err}");
        assert!(err.contains("`commit`"), "{bad}: {err}");
        assert!(err.contains("full lowercase 40-hex"), "{bad}: {err}");
        assert!(err.contains(&bad), "{bad}: {err}");
    }
}

#[test]
fn schema_one_content_audit_rejects_commit_refs_that_are_not_full_lowercase_40hex() {
    let good = "9dfec1a9cf3d359c83ef24306ffe40cc7a29a216";
    for bad in [
        "main".to_string(),
        good.to_uppercase(),
        good[..39].to_string(),
        format!("{good}0"),
        "g".repeat(40),
    ] {
        let table = content_audit_pin_table(Some("0.17"), "0.17.1").replace(
            &format!("commit = \"{good}\""),
            &format!("commit = \"{bad}\""),
        );
        let err = parse_content_audit(&table).unwrap_err();
        assert!(err.contains("[content_audit]"), "{bad}: {err}");
        assert!(err.contains("`commit`"), "{bad}: {err}");
        assert!(err.contains("full lowercase 40-hex"), "{bad}: {err}");
        assert!(err.contains(&bad), "{bad}: {err}");
    }
}

#[test]
fn manifest_covers_every_corpus_on_disk() {
    let manifest = Manifest::load(&fixtures_root().join("MANIFEST.toml"));
    for name in corpora() {
        // every corpus has at least one pinned capture file
        assert!(
            manifest
                .pinned_files()
                .any(|(k, _)| k.starts_with(&format!("captures/{name}/"))),
            "corpus '{name}' has no pinned captures in MANIFEST.toml"
        );
    }
}

#[test]
fn every_pinned_file_exists_and_hashes() {
    let manifest = Manifest::load(&fixtures_root().join("MANIFEST.toml"));
    let root = fixtures_root();
    let mut checked = 0;
    for (rel, _) in manifest.pinned_files() {
        let path = root.join(rel);
        let bytes = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("pinned file missing: {rel} at {path:?}: {e}"));
        manifest.verify(rel, &bytes).unwrap();
        checked += 1;
    }
    assert!(
        checked > 100,
        "manifest should pin hundreds of files, got {checked}"
    );
}

#[test]
fn manifest_pins_one_migration_lab_build_outside_the_file_list() {
    let manifest = Manifest::load(&fixtures_root().join("MANIFEST.toml"));
    let lab = manifest
        .migration_lab
        .as_ref()
        .expect("[migration_lab] pin");
    assert_eq!(lab.commit.len(), 40, "{}", lab.commit);
    assert!(lab.commit.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(lab.tool_id.starts_with("boris-migration-lab/"));
    assert!(lab.repo.starts_with("https://"));
    let numeric = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'))
    };
    let series: Vec<&str> = lab.zig_series.split('.').collect();
    assert_eq!(series.len(), 2, "{}", lab.zig_series);
    assert!(
        series.iter().all(|part| numeric(part)),
        "{}",
        lab.zig_series
    );
    let version: Vec<&str> = lab.zig_version.split('.').collect();
    assert_eq!(version.len(), 3, "{}", lab.zig_version);
    assert!(
        version.iter().all(|part| numeric(part)),
        "{}",
        lab.zig_version
    );
    assert_eq!(version[0], series[0]);
    assert_eq!(version[1], series[1]);
    // A tool pin is not a capture: it must not join the hashed file list.
    assert!(
        manifest
            .pinned_files()
            .all(|(k, _)| k.starts_with("captures/") || k.starts_with("corpus-src/"))
    );
}

#[test]
fn manifest_pins_one_content_audit_build_with_machine_provenance() {
    let manifest = Manifest::load(&fixtures_root().join("MANIFEST.toml"));
    let audit = manifest
        .content_audit
        .as_ref()
        .expect("[content_audit] pin");
    assert_eq!(audit.commit.len(), 40, "{}", audit.commit);
    assert!(audit.commit.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        audit.repo,
        "https://github.com/drawmeanelephant/boris-content-audit"
    );
    assert_eq!(
        audit.implementation_version,
        audit
            .tool_id
            .strip_prefix("boris-content-audit/")
            .expect("content-audit release id prefix")
    );
    assert_eq!(audit.build_info_format, "boris-content-audit-build-info");
    assert_eq!(audit.build_info_schema_version, "1");
    assert!(
        audit.boris_grammar_pin.starts_with('v'),
        "{}",
        audit.boris_grammar_pin
    );
}

#[test]
fn every_corpus_has_a_pinned_ir_capture() {
    let root = fixtures_root().join("ir");
    let manifest = Manifest::load(&root.join("MANIFEST.toml"));
    for name in corpora() {
        let c = cv_fixtures::ir_capture(&name);
        for f in ["stdout.txt", "stderr.txt", "exit-code.txt"] {
            c.file(f);
        }
    }
    for (rel, _) in manifest.pinned_files() {
        manifest
            .verify(rel, &std::fs::read(root.join(rel)).unwrap())
            .unwrap();
    }
}

fn ir(out: &str) -> Verb {
    Verb::Ir {
        out: out.into(),
        input: None,
    }
}

#[test]
fn stub_engine_replays_the_captured_ir_projection() {
    use cv_core::engine::ExitClass;
    use cv_fixtures::stub_engine::IR_CAPTURE_OUT;

    let engine = StubEngine::new("happy");
    let exit = engine.run(&ir(IR_CAPTURE_OUT), Box::new(|_| {})).unwrap();
    assert_eq!(exit, ExitClass::Ok);
    assert!(matches!(
        engine.sent().as_slice(),
        [
            EngineEvent::BuildFinished { pages_written: 0, .. },
            EngineEvent::VerbFinished { verb, exit: ExitClass::Ok },
        ] if verb == "ir"
    ));

    let engine = StubEngine::new("broken-frontmatter");
    let exit = engine.run(&ir(IR_CAPTURE_OUT), Box::new(|_| {})).unwrap();
    assert_eq!(exit, ExitClass::ContentFailure);
    match &engine.sent()[0] {
        EngineEvent::BuildFailed { diagnostics, .. } => {
            assert_eq!(diagnostics[0].code, "EFRONTMATTER");
        }
        e => panic!("expected BuildFailed, got {e:?}"),
    }
    // Only the captured spelling replays.
    assert!(engine.run(&ir(".boris"), Box::new(|_| {})).is_err());
}

#[test]
fn corpus_reads_are_hash_verified() {
    let c: Corpus = corpus("happy");
    // round-trips through manifest verification
    let ndjson = c.file_str("watch/session.ndjson");
    assert!(ndjson.lines().next().unwrap().contains("\"hello\""));
}

#[test]
fn stub_engine_replays_captured_exit_codes() {
    let engine = StubEngine::new("broken-frontmatter");
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&events);
    let exit = engine
        .run(
            &Verb::Build,
            Box::new(move |e| sink.lock().unwrap().push(e)),
        )
        .unwrap();
    assert_eq!(exit, cv_core::engine::ExitClass::ContentFailure);
    // Like ProcessEngine: the one-shot build (with its stderr diagnostics)
    // then `VerbFinished`.
    assert_eq!(events.lock().unwrap().len(), 2);
    match &engine.sent()[0] {
        EngineEvent::BuildFailed { diagnostics, .. } => {
            assert_eq!(diagnostics.len(), 1);
            assert_eq!(diagnostics[0].code, "EFRONTMATTER");
            assert_eq!(diagnostics[0].span.as_ref().unwrap().path, "index.md");
            assert!(diagnostics[0].build_version.is_some());
        }
        e => panic!("expected BuildFailed, got {e:?}"),
    }
}

#[test]
fn stub_engine_maps_watch_diagnostics() {
    let engine = StubEngine::new("dogfood");
    let _h = engine.replay_watch(Box::new(|_| {}));
    let failed: Vec<_> = engine
        .sent()
        .into_iter()
        .filter_map(|e| match e {
            EngineEvent::BuildFailed { diagnostics, .. } => Some(diagnostics),
            _ => None,
        })
        .collect();
    assert!(!failed.is_empty());
    let d = &failed[0][0];
    assert_eq!(d.code, "ELAYOUT");
    assert_eq!(
        d.span.as_ref().unwrap().path,
        "themes/boris/layouts/main.html"
    );
}

#[test]
fn stub_engine_replays_watch_session() {
    let engine = StubEngine::new("happy");
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&events);
    let _h = engine
        .watch(Box::new(move |e| sink.lock().unwrap().push(e)))
        .unwrap();
    assert!(!events.lock().unwrap().is_empty());
    // first meaningful engine event records the hello handshake
    let sent = engine.sent();
    assert!(sent.iter().any(|e| matches!(
        e,
        cv_core::events::engine::EngineEvent::WatchSessionStarted { schema: 1, .. }
    )));
}

#[test]
fn stub_store_roundtrip_and_query() {
    let store = StubStore::new();
    let ns = Namespace("research.notes".into());
    let id = cv_core::id::StableId("n1".into());
    store
        .put_blocking(&ns, &id, &serde_json::json!({"status": "open", "count": 3}))
        .unwrap();
    assert!(store.get_blocking(&ns, &id).unwrap().is_some());

    let pred = Predicate {
        conj: vec![cv_core::store::Term {
            field: "status".into(),
            op: cv_core::store::Op::Eq,
            value: cv_core::id::AttrValue::Text("open".into()),
        }],
    };
    assert_eq!(store.query_blocking(&ns, &pred).unwrap().len(), 1);
}

#[test]
fn mode_flag_corpora_have_green_captures() {
    for name in ["happy-textile", "cook-one"] {
        let c = corpus(name);
        for verb in ["build-modeflag", "validate-modeflag"] {
            assert_eq!(
                c.file_str(&format!("{verb}/exit-code.txt")).trim(),
                "0",
                "{name}/{verb} should be a green capture"
            );
        }
        assert!(
            c.file_str("dist-modeflag/dist/_boris/proof/proof-pack.json")
                .contains("\"boris-publication-proof-pack\""),
            "{name} should carry a mode-flag proof pack"
        );
    }
    // the mode flag is required: without it the build fails mode selection
    assert_eq!(
        corpus("happy-textile")
            .file_str("build/exit-code.txt")
            .trim(),
        "1"
    );
    assert_eq!(
        corpus("cook-one").file_str("build/exit-code.txt").trim(),
        "1"
    );
}

#[test]
fn stub_engine_refuses_verbs_without_a_capture() {
    let engine = StubEngine::new("happy");
    let r = engine.run(
        &Verb::Custom {
            name: "x".into(),
            args: vec![],
        },
        Box::new(|_| {}),
    );
    assert!(
        r.is_err(),
        "a verb with no captured bytes can't replay build evidence"
    );
}

#[test]
#[should_panic(expected = "plain relative path")]
fn fixture_paths_cannot_escape_the_tree() {
    corpus("happy").file("../MANIFEST.toml");
}

#[test]
#[should_panic(expected = "plain relative path")]
fn corpus_names_cannot_escape_the_tree() {
    corpus("../fixtures");
}

fn init(dir: &std::path::Path, archetype: &str) -> cv_core::Result<cv_core::engine::ExitClass> {
    StubEngine::new("happy").run(
        &Verb::Init {
            dir: dir.display().to_string(),
            archetype: archetype.into(),
        },
        Box::new(|_| {}),
    )
}

#[test]
fn stub_init_writes_the_captured_starter_and_refuses_a_folder_that_is_not_empty() {
    use cv_core::engine::ExitClass;
    let t = tempfile::tempdir().unwrap();
    let site = t.path().join("site");
    assert_eq!(init(&site, "docs").unwrap(), ExitClass::Ok);
    for rel in [
        "boris.json",
        "content/index.md",
        "themes/boris/layouts/main.html",
    ] {
        assert!(site.join(rel).is_file(), "{rel} not written");
    }
    let c = corpus(cv_fixtures::INIT);
    assert_eq!(
        std::fs::read(site.join("boris.json")).unwrap(),
        c.file("docs/tree/boris.json")
    );
    assert!(
        c.file_str("docs/stderr.txt")
            .contains("verified: starter compiled")
    );

    assert_eq!(init(&site, "docs").unwrap(), ExitClass::UsageError);
    assert!(StubEngine::init_report("refuse").contains("not empty"));
    assert!(
        init(&t.path().join("other"), "garden").is_err(),
        "garden was never captured"
    );
}

#[test]
fn init_captures_are_not_a_corpus() {
    assert!(!corpora().contains(&cv_fixtures::INIT.to_string()));
    assert!(StubEngine::init_help().contains("--type NAME"));
}

#[test]
fn content_audit_captures_are_merged_and_provenance_is_exact() {
    let manifest = Manifest::load(&fixtures_root().join("MANIFEST.toml"));
    let captures = manifest
        .content_audit_captures
        .as_ref()
        .expect("[content_audit_captures] missing");
    assert_eq!(captures.tool_id, "boris-content-audit/0.2.0");
    assert_eq!(captures.commit, "9dfec1a9cf3d359c83ef24306ffe40cc7a29a216");
    assert_eq!(captures.capture_root, "/CAPTURE_ROOT");
    assert_eq!(
        captures.capture_command,
        "scripts/capture-content-audit-fixtures.sh"
    );
    for path in [
        "captures/content-audit/clean/out/report.v2.json",
        "captures/content-audit/policy-findings/out/report.v2.json",
        "captures/content-audit/delta/result/out/report.v2.json",
        "captures/content-audit/missing-policy/stderr.txt",
        "corpus-src/content-audit-clean/policy.json",
    ] {
        assert!(
            manifest.pinned_files().any(|(pinned, _)| pinned == path),
            "{path} not pinned"
        );
    }
}

#[test]
fn corpora_excludes_content_audit_inputs_and_capture_tree() {
    assert!(
        !corpora()
            .iter()
            .any(|name| name.starts_with("content-audit")),
        "content-audit fixture inputs are not Boris corpora: {:?}",
        corpora()
    );
}
