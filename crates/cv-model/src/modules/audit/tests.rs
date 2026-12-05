use super::*;
use crate::dialog::{DialogAnswer, Pick};
use crate::module::{CommandPort, DialogPort, OutputRecord, PageRecord};
use crate::modules::activity::tests::env;
use cv_contracts::content_audit::{CoverageState, ReportV2, ScopeTotals, ScopeType};
use cv_core::events::engine::BuildPhase;
use std::collections::BTreeSet;

fn fixture(rel: &str) -> Vec<u8> {
    std::fs::read(
        cv_fixtures::fixtures_root()
            .join("captures/happy/dist/dist")
            .join(rel),
    )
    .unwrap()
}

const PAGES: &[(&str, &str)] = &[
    ("index.md", "index.html"),
    ("guides/getting-started.md", "guides/getting-started.html"),
    ("guides/publishing.md", "guides/publishing.html"),
];

fn snap() -> ProjectSnapshot {
    ProjectSnapshot {
        epoch: 1,
        outputs: PAGES
            .iter()
            .map(|(_, h)| OutputRecord {
                path: (*h).into(),
                kind: "html-page".into(),
                ..Default::default()
            })
            .collect(),
        pages: PAGES
            .iter()
            .map(|(p, h)| PageRecord {
                path: (*p).into(),
                id: p.trim_end_matches(".md").into(),
                output: Some((*h).into()),
                ..Default::default()
            })
            .collect(),
        artifact_root: Some("dist".into()),
        ..Default::default()
    }
}

fn port(records: Vec<(DedupKey, FindingLifecycle)>) -> MemoryPort {
    MemoryPort {
        files: PAGES
            .iter()
            .map(|(_, h)| (h.to_string(), fixture(h)))
            .collect(),
        records,
    }
}

fn built(n: u64) -> Envelope {
    env(
        n,
        EngineEvent::BuildFinished {
            phase: BuildPhase::Initial,
            pages_written: 3,
            diagnostics: vec![],
            duration_ms: 5,
        },
    )
}

fn module(records: Vec<(DedupKey, FindingLifecycle)>) -> AuditModule {
    let mut m = AuditModule::new(Box::new(port(records)), default_ruleset());
    m.load(&snap());
    m
}

fn first_open(m: &AuditModule) -> String {
    m.row(Some("open"), 0).key
}

#[test]
fn build_finished_evaluates_into_the_mailbox() {
    let mut m = module(vec![]);
    assert_eq!(m.badge(), None, "no badge before the first build");
    assert!(m.ingest(&built(1)));
    let open = m.list_len(Some("open"));
    assert!(open > 0, "the happy corpus has open findings");
    assert_eq!(m.badge(), Some(open as u64));
    assert_eq!(
        m.refresh(),
        Some(Refresh {
            opened: open as u32,
            fixed: 0,
            carried: 0
        })
    );
    let r = m.row(Some("open"), 0);
    assert!(r.rail.is_some() && r.badge.as_ref().is_some_and(|c| c.text == "open"));
    let nav = m.nav();
    for k in ["open", "snoozed", "pack:seo-core", "pack:a11y-content"] {
        assert!(nav.items.iter().any(|i| i.key == k), "{k}");
    }
    assert!(nav.items.iter().any(|i| i.key.starts_with("rule:")));
    assert!(nav.items.iter().any(|i| i.key.starts_with("noun:")));
    assert!(m.ingest(&built(2)));
    let r2 = m.refresh().unwrap();
    assert_eq!(
        (r2.opened, r2.carried),
        (0, open as u32),
        "same build carries"
    );
}

#[test]
fn heuristic_findings_never_block() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    let heuristic: Vec<_> = m
        .entries()
        .iter()
        .filter(|e| e.af.finding.tier == AuthorityTier::Heuristic)
        .collect();
    assert!(!heuristic.is_empty());
    assert!(heuristic.iter().all(|e| !e.af.blocks_publish()));
    for i in 0..m.list_len(Some("blocking")) {
        let k = m.row(Some("blocking"), i).key;
        assert_ne!(
            m.entry(&k).unwrap().af.finding.tier,
            AuthorityTier::Heuristic
        );
    }
}

#[test]
fn the_inspector_shows_the_publish_gate_as_a_chip() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    let gate = |k: &str| m.inspector(k).badges.last().cloned().unwrap();
    let heuristic: Vec<_> = m
        .entries()
        .iter()
        .filter(|e| e.af.finding.tier == AuthorityTier::Heuristic)
        .map(|e| e.id.clone())
        .collect();
    assert!(!heuristic.is_empty());
    for k in &heuristic {
        assert_eq!(gate(k), Chip::new("does not block publishing", Tone::Dim));
        assert_eq!(m.inspector(k).badges[0].text, "heuristic (advisory)");
    }
    for i in 0..m.list_len(Some("blocking")) {
        let k = m.row(Some("blocking"), i).key;
        assert_eq!(gate(&k), Chip::new("blocks publishing", Tone::Error));
    }
}

#[test]
fn lifecycle_commands_disclose_missing_selection_until_a_finding_is_selected() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    for id in ["audit.snooze", "audit.wontfix", "audit.reopen"] {
        let c = m.commands().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(
            c.disabled.as_deref(),
            Some("select a finding first"),
            "{id}"
        );
    }
    let key = first_open(&m);
    m.select(Some(&key));
    for id in ["audit.snooze", "audit.wontfix", "audit.reopen"] {
        let c = m.commands().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(c.disabled, None, "{id}");
    }
}

#[test]
fn snooze_survives_the_next_build_and_a_reopen() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    let before = m.badge().unwrap();
    let key = first_open(&m);
    m.select(Some(&key));
    let st = m.run("audit.snooze");
    assert!(matches!(&st[..], [Intent::Outcome(s)] if s.ends_with("snoozed")));
    assert_eq!(m.badge(), Some(before - 1));
    assert_eq!(m.list_len(Some("snoozed")), 1);
    assert_eq!(
        m.row(Some("snoozed"), 0).badge.map(|c| c.text).as_deref(),
        Some("snoozed")
    );
    m.ingest(&built(2));
    assert_eq!(m.entry(&key).unwrap().state, FindingLifecycle::Ignored);
    assert_eq!(m.badge(), Some(before - 1));

    // A fresh module over the same persisted records keeps the snooze.
    let dk = m.entry(&key).unwrap().af.finding.key.clone();
    let mut m2 = module(vec![(dk.clone(), FindingLifecycle::Ignored)]);
    m2.ingest(&built(1));
    assert_eq!(m2.entry(&key).unwrap().state, FindingLifecycle::Ignored);
    assert_eq!(m2.badge(), Some(before - 1));
    let mut m3 = module(vec![
        (dk.clone(), FindingLifecycle::Ignored),
        (dk, FindingLifecycle::Open),
    ]);
    m3.ingest(&built(1));
    assert_eq!(m3.badge(), Some(before), "reopen is the last word");

    m.select(Some(&key));
    m.run("audit.reopen");
    assert_eq!(m.badge(), Some(before));
}

#[test]
fn vanished_findings_become_fixed_and_reopen_on_return() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    let mut s = snap();
    s.outputs.retain(|o| o.path != "index.html");
    m.load(&s);
    m.ingest(&built(2));
    let fixed = m.list_len(Some("fixed"));
    assert!(fixed > 0);
    assert_eq!(m.refresh().unwrap().fixed as usize, fixed);
    assert_eq!(m.row(Some("fixed"), 0).tone, Tone::Ok);
    m.load(&snap());
    m.ingest(&built(3));
    assert_eq!(m.list_len(Some("fixed")), 0);
}

#[test]
fn unreadable_artifacts_degrade_to_not_checked() {
    let mut m = AuditModule::new(Box::new(MemoryPort::default()), default_ruleset());
    m.load(&snap());
    m.ingest(&built(1));
    assert!(m.list_len(Some("limited")) > 0);
    let k = m.row(Some("limited"), 0).key;
    let r = m.reading(&k);
    assert!(
        r.lines
            .iter()
            .any(|l| l.tone == Tone::Warn && l.text.contains("unreadable"))
    );
    m.select(Some(&k));
    assert!(
        matches!(&m.run("audit.snooze")[..], [Intent::Outcome(s)] if s.contains("not checked"))
    );
}

#[test]
fn unreadable_rebuild_keeps_previous_findings_unresolved() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    let before = m.open_count();
    let key = first_open(&m);
    m.select(Some(&key));
    m.run("audit.snooze");
    let mut unavailable = snap();
    unavailable.artifact_root = None;
    m.load(&unavailable);
    m.ingest(&built(2));
    assert_eq!(m.list_len(Some("fixed")), 0);
    assert_eq!(m.open_count(), before - 1);
    assert_eq!(m.entry(&key).unwrap().state, FindingLifecycle::Ignored);
    assert!(m.list_len(Some("limited")) > 0);
    assert!(
        m.reading(&key)
            .lines
            .iter()
            .any(|l| l.text.contains("last good build"))
    );
    m.load(&snap());
    m.ingest(&built(3));
    assert_eq!(m.entry(&key).unwrap().state, FindingLifecycle::Ignored);
    assert_eq!(m.open_count(), before - 1);
}

#[test]
fn failed_build_marks_findings_stale() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    let k = first_open(&m);
    assert!(m.ingest(&env(
        2,
        EngineEvent::BuildFailed {
            phase: BuildPhase::Rebuild,
            diagnostics: vec![],
            recoverable: true,
        }
    )));
    assert!(
        m.reading(&k)
            .lines
            .iter()
            .any(|l| l.text.contains("last good build"))
    );
}

#[test]
fn default_ruleset_is_documented_packs() {
    let ids: Vec<_> = default_ruleset()
        .packs()
        .iter()
        .map(|p| p.meta.id.clone())
        .collect();
    assert_eq!(ids, DEFAULT_PACKS);
}

#[test]
fn migration_lab_link_audit_findings_are_heuristic_and_never_block_publish() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    m.merge_link_audit(
        "import-1-link-audit",
        &[LinkAuditEvidence {
            source: "index.html".into(),
            target: "/missing".into(),
            line: 3,
            kind: "missing_route".into(),
            reason: "local href did not resolve to a generated file".into(),
        }],
    );
    assert_eq!(m.entries.len(), 1);
    let entry = m.entries.first().unwrap();
    assert_eq!(entry.af.pack, LINK_AUDIT_PACK);
    assert_eq!(entry.af.finding.tier, AuthorityTier::Heuristic);
    assert_eq!(entry.af.finding.severity, Severity::Error);
    assert!(!entry.af.blocks_publish());
    assert!(
        entry
            .af
            .finding
            .evidence
            .summary
            .contains("cannot block publish")
    );
    assert!(entry.af.finding.evidence.summary.contains("at line 3"));
}

fn link_evidence() -> LinkAuditEvidence {
    LinkAuditEvidence {
        source: "index.html".into(),
        target: "/missing".into(),
        line: 3,
        kind: "missing_route".into(),
        reason: "local href did not resolve to a generated file".into(),
    }
}

#[test]
fn link_audit_lifecycle_survives_a_later_run_with_the_same_finding() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    m.merge_link_audit("import-1-link-audit", &[link_evidence()]);
    let key = m.entries.first().unwrap().id.clone();
    m.select(Some(&key));
    m.run("audit.snooze");
    m.merge_link_audit("import-2-link-audit", &[link_evidence()]);
    assert_eq!(m.entries.len(), 1);
    assert_eq!(m.entries[0].state, FindingLifecycle::Ignored);
    assert_eq!(
        m.entries[0].af.finding.evidence.detail.as_ref().unwrap()["run_id"],
        "import-2-link-audit"
    );
}

#[test]
fn link_audit_rows_survive_a_rebuild() {
    let mut m = module(vec![]);
    m.merge_link_audit("import-1-link-audit", &[link_evidence()]);
    m.ingest(&built(1));
    let e = m
        .entries()
        .iter()
        .find(|e| e.af.pack == LINK_AUDIT_PACK)
        .unwrap();
    assert_eq!(e.state, FindingLifecycle::Open);
}

#[test]
fn snoozed_link_audit_rows_stay_snoozed_across_a_rebuild() {
    let mut m = module(vec![]);
    m.merge_link_audit("import-1-link-audit", &[link_evidence()]);
    let key = m.entries.first().unwrap().id.clone();
    m.select(Some(&key));
    m.run("audit.snooze");
    m.ingest(&built(1));
    let e = m
        .entries()
        .iter()
        .find(|e| e.af.pack == LINK_AUDIT_PACK)
        .unwrap();
    assert_eq!(e.state, FindingLifecycle::Ignored);
}

#[test]
fn an_empty_link_audit_result_marks_prior_rows_fixed() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    m.merge_link_audit("import-1-link-audit", &[link_evidence()]);
    m.merge_link_audit("import-2-link-audit", &[]);
    assert_eq!(m.entries.len(), 1);
    assert_eq!(m.entries[0].state, FindingLifecycle::Fixed);
    assert_eq!(m.list_len(Some("open")), 0);
    assert_eq!(m.list_len(Some("fixed")), 1);
}

#[test]
fn content_policy_candidates_are_sorted_deduped_and_keep_root_keys() {
    let pages = vec![
        PageRecord {
            path: "zeta/deep/page.md".into(),
            ..Default::default()
        },
        PageRecord {
            path: "alpha/post.md".into(),
            ..Default::default()
        },
        PageRecord {
            path: "alpha/other.mdx".into(),
            ..Default::default()
        },
        PageRecord {
            path: "index.md".into(),
            ..Default::default()
        },
        PageRecord {
            path: "recipes/soup.cook".into(),
            ..Default::default()
        },
        PageRecord {
            path: "legacy/page.textile".into(),
            ..Default::default()
        },
    ];
    assert_eq!(
        collection_hints(&pages),
        PolicyCollectionHints {
            markdown_collections: vec!["alpha".into(), "zeta".into()],
            root_level_collections: vec!["index.md".into()],
            textile_pages: 1,
            cooklang_pages: 1,
        }
    );
}

#[test]
fn absent_policy_dialog_explains_zero_population_and_explicit_authoring() {
    let mut m = module(vec![]);
    let intents = m.run(POLICY_SETUP);
    let [Intent::Dialog(spec)] = intents.as_slice() else {
        panic!("expected one dialog, got {intents:?}");
    };
    assert_eq!(spec.id, POLICY_SETUP);
    assert!(
        spec.actions.iter().any(|a| a.id == "create"),
        "{:?}",
        spec.actions
    );
    assert!(
        spec.actions.iter().any(|a| a.id == "import"),
        "{:?}",
        spec.actions
    );
    let body = spec.body.as_deref().unwrap();
    for text in [
        ".cv/content-audit-policy.json",
        "intentional zero-population policy, never a clean pass",
        "local to this checkout",
        "never start an audit",
        "authoring aids only",
    ] {
        assert!(body.contains(text), "missing {text:?} in {body}");
    }
}

#[test]
fn policy_setup_lookup_does_not_create_or_import() {
    let policy = MemoryPolicyPort::default();
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(policy),
    );
    m.run(POLICY_SETUP);
    let intents = m.answer(
        POLICY_SETUP,
        &DialogAnswer {
            action: Some("create".into()),
            ..Default::default()
        },
    );
    assert!(
        intents
            .iter()
            .any(|i| matches!(i, Intent::EditWorkspacePath(path) if path == POLICY_PATH)),
        "{intents:?}"
    );
    assert!(
        intents.iter().any(
            |i| matches!(i, Intent::Outcome(text) if text.contains("Created empty starter policy"))
        ),
        "{intents:?}"
    );
}

#[test]
fn policy_import_is_file_picked_then_written_without_running_an_audit() {
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(MemoryPolicyPort::default()),
    );
    let intents = m.answer(
        POLICY_SETUP,
        &DialogAnswer {
            action: Some("import".into()),
            ..Default::default()
        },
    );
    assert!(
        matches!(&intents[..], [Intent::Pick { id, pick: Pick::File(filters) }] if id == POLICY_IMPORT && !filters.is_empty()),
        "{intents:?}"
    );
    let mut values = BTreeMap::new();
    values.insert(
        crate::dialog::PATH.to_string(),
        crate::dialog::Value::Path("selected.json".into()),
    );
    let intents = m.answer(
        POLICY_IMPORT,
        &DialogAnswer {
            action: Some(crate::dialog::PATH.into()),
            values,
            ..Default::default()
        },
    );
    assert!(
        intents
            .iter()
            .any(|i| matches!(i, Intent::EditWorkspacePath(path) if path == POLICY_PATH)),
        "{intents:?}"
    );
}

#[test]
fn unusable_policy_dialog_distinguishes_local_refusal_from_malformed_policy() {
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(MemoryPolicyPort {
            state: PolicyFileState::Unusable {
                reason: "the policy path is a symlink".into(),
            },
            ..Default::default()
        }),
    );
    let intents = m.run(POLICY_SETUP);
    let [Intent::Dialog(spec)] = intents.as_slice() else {
        panic!("expected one dialog, got {intents:?}");
    };
    let body = spec.body.as_deref().unwrap();
    assert!(body.contains("nothing ran"));
    assert!(body.contains("distinct from a malformed policy"));
    assert!(body.contains("judged only by boris-content-audit"));
}

fn content_report(rel: &str) -> ReportV2 {
    let path = cv_fixtures::fixtures_root()
        .join("captures/content-audit")
        .join(rel)
        .join("out/report.v2.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    ReportV2::decode(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn content_run(rel: &str, run_id: &str) -> ContentAuditCompleteRun {
    ContentAuditCompleteRun::new(run_id, content_report(rel))
}

fn merge_content_report(m: &mut AuditModule, rel: &str, run_id: &str) {
    m.merge_content_audit(ContentAuditEvidence::complete(content_run(rel, run_id)));
}

fn content_rows(m: &AuditModule) -> Vec<&Entry> {
    m.entries()
        .iter()
        .filter(|e| e.af.pack == CONTENT_AUDIT_PACK)
        .collect()
}

fn content_row<'a>(m: &'a AuditModule, code: &str) -> &'a Entry {
    content_rows(m)
        .into_iter()
        .find(|e| e.af.finding.code == code)
        .unwrap_or_else(|| panic!("no content-audit row {code}"))
}

fn scrub_content_findings(report: &mut ReportV2) {
    report.exceptions.clear();
    report.missing_coverage.clear();
    report.alignment.records.clear();
    for record in &mut report.records {
        record.malformed_units = 0;
        record.malformed_unit_details.clear();
        if let Some(coverage) = &mut record.coverage {
            for item in coverage {
                item.state = CoverageState::PresentSubstantive;
            }
        }
    }
}

#[test]
fn content_audit_policy_findings_project_rows_and_report_metadata() {
    let report = content_report("policy-findings");
    let policy_digest = report.policy_digest.clone();
    let mut run = ContentAuditCompleteRun::new("audit-run-1", report);
    run.evidence_path = Some(".cv/content-audit/audit-run-1/report.v2.json".into());
    run.staleness = ContentAuditStaleness::Current;
    run.delta_basis.previous_report_path = Some(".cv/content-audit/previous/report.json".into());
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    m.merge_content_audit(ContentAuditEvidence::complete(run));

    let rows = content_rows(&m);
    assert_eq!(rows.len(), 5);
    let codes: BTreeSet<_> = rows.iter().map(|e| e.af.finding.code.as_str()).collect();
    assert_eq!(
        codes.iter().copied().collect::<Vec<_>>(),
        [
            "content_audit_alignment_orphan",
            "content_audit_coverage_present_empty",
            "content_audit_coverage_present_placeholder",
            "content_audit_malformed_unit",
            "content_audit_missing_coverage",
        ]
    );
    let missing = content_row(&m, "content_audit_missing_coverage");
    assert_eq!(missing.af.finding.subject.stable.0, "lorelog/missing");
    assert_eq!(
        missing.af.finding.subject.kind,
        NounKind::register(noun_kind::PAGE)
    );
    assert_eq!(
        content_row(&m, "content_audit_alignment_orphan")
            .af
            .finding
            .subject
            .stable
            .0,
        "haikus/hai-orphan"
    );

    let detail = missing.af.finding.evidence.detail.as_ref().unwrap();
    assert_eq!(detail["run_id"], "audit-run-1");
    assert_eq!(detail["tool"]["version"], "0.2.0");
    assert_eq!(detail["tool"]["release_id"], "boris-content-audit/0.2.0");
    assert_eq!(detail["policy_digest"], policy_digest);
    assert_eq!(detail["scope"]["type"], "all");
    assert_eq!(detail["staleness"], "current");
    assert_eq!(
        detail["delta_basis"]["previous_report_path"],
        ".cv/content-audit/previous/report.json"
    );
    assert_eq!(
        detail["evidence_path"],
        ".cv/content-audit/audit-run-1/report.v2.json"
    );
    assert_eq!(detail["attribution"], "canonical");

    let reading = m.reading(&missing.id);
    for label in [
        "tool",
        "run",
        "policy digest",
        "scope",
        "lifecycle population",
        "latest population",
        "staleness",
        "delta basis",
        "evidence",
        "attribution",
    ] {
        assert!(
            reading
                .lines
                .iter()
                .any(|l| l.label.as_deref() == Some(label)),
            "reading missing {label}"
        );
    }
    let inspector = m.inspector(&missing.id);
    for label in [
        "tool",
        "run",
        "policy digest",
        "scope",
        "lifecycle population",
        "latest population",
        "staleness",
        "delta basis",
        "evidence",
        "attribution",
    ] {
        assert!(
            inspector.fields.iter().any(|(k, _)| k == label),
            "inspector missing {label}"
        );
    }
}

#[test]
fn content_audit_pack_cannot_block_publication() {
    assert!(
        cv_rules::Ruleset::v1()
            .packs()
            .iter()
            .all(|p| p.meta.id != CONTENT_AUDIT_PACK),
        "the publish preflight ruleset must not load the evidence pack"
    );
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "malformed-record", "audit-run-1");
    let rows = content_rows(&m);
    assert!(!rows.is_empty());
    assert!(
        rows.iter()
            .all(|e| e.af.finding.tier == AuthorityTier::Heuristic)
    );
    assert!(rows.iter().all(|e| !e.af.blocks_publish()));
    assert!(
        rows.iter()
            .any(|e| e.af.finding.severity == Severity::Error)
    );
    assert_eq!(m.list_len(Some("blocking")), 0);
    for row in rows {
        assert!(
            row.af
                .finding
                .evidence
                .summary
                .contains(CONTENT_AUDIT_AUTHORITY),
            "authority copy missing from {}",
            row.af.finding.code
        );
        assert!(
            m.reading(&row.id)
                .lines
                .iter()
                .any(|l| l.label.as_deref() == Some("publish")
                    && l.text == "advisory — does not block publishing")
        );
        assert!(
            m.inspector(&row.id)
                .badges
                .iter()
                .any(|c| c.text == "does not block publishing")
        );
    }
}

#[test]
fn content_audit_rows_survive_a_rebuild() {
    let mut m = module(vec![]);
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    m.ingest(&built(1));
    assert!(
        content_rows(&m)
            .iter()
            .all(|e| e.state == FindingLifecycle::Open)
    );
}

#[test]
fn snoozed_content_audit_rows_survive_repeats_and_rebuilds() {
    let mut m = module(vec![]);
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    let key = content_row(&m, "content_audit_missing_coverage").id.clone();
    m.select(Some(&key));
    m.run("audit.snooze");

    merge_content_report(&mut m, "policy-findings", "audit-run-2");
    let row = content_row(&m, "content_audit_missing_coverage");
    assert_eq!(row.state, FindingLifecycle::Ignored);
    assert_eq!(
        row.af.finding.evidence.detail.as_ref().unwrap()["run_id"],
        "audit-run-2"
    );

    m.ingest(&built(1));
    assert_eq!(
        content_row(&m, "content_audit_missing_coverage").state,
        FindingLifecycle::Ignored
    );

    let key = content_row(&m, "content_audit_missing_coverage")
        .af
        .finding
        .key
        .clone();
    let mut restarted = AuditModule::new(
        Box::new(port(vec![(key, FindingLifecycle::Ignored)])),
        default_ruleset(),
    );
    restarted.load(&snap());
    merge_content_report(&mut restarted, "policy-findings", "audit-run-1");
    assert_eq!(
        content_row(&restarted, "content_audit_missing_coverage").state,
        FindingLifecycle::Ignored,
        "the DedupKey sidecar must carry the snooze across a module restart"
    );
}

#[test]
fn a_populated_clean_report_fixes_only_the_same_population() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    assert!(!content_rows(&m).is_empty());

    merge_content_report(&mut m, "clean", "audit-run-2");
    let rows = content_rows(&m);
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|e| e.state == FindingLifecycle::Fixed));
    assert_eq!(m.list_len(Some("open")), 0);
    assert_eq!(m.list_len(Some("fixed")), rows.len());
}

#[test]
fn zero_population_merges_disclosure_without_fixing_prior_rows() {
    let mut zero = content_report("policy-findings");
    zero.coverage_overall.expected = 0;
    scrub_content_findings(&mut zero);

    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    let prior: Vec<_> = content_rows(&m).iter().map(|e| e.id.clone()).collect();
    assert!(!prior.is_empty());

    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-2", zero),
    ));
    for id in &prior {
        assert_eq!(
            m.entry(id).unwrap().state,
            FindingLifecycle::Open,
            "zero-population evidence must not fix {id}"
        );
    }
    let disclosure = content_row(&m, "content_audit_empty_population");
    assert_eq!(disclosure.state, FindingLifecycle::Open);
    assert_eq!(
        disclosure.af.finding.evidence.detail.as_ref().unwrap()["attribution"],
        "report_scope"
    );
    let disclosure_id = disclosure.id.clone();

    merge_content_report(&mut m, "clean", "audit-run-3");
    for id in &prior {
        assert_eq!(m.entry(id).unwrap().state, FindingLifecycle::Fixed);
    }
    assert_eq!(
        m.entry(&disclosure_id).unwrap().state,
        FindingLifecycle::Fixed,
        "a later populated clean report supersedes the zero-population disclosure"
    );
}

#[test]
fn scoped_and_policy_digest_mismatches_do_not_fix_prior_rows() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    let prior: Vec<_> = content_rows(&m).iter().map(|e| e.id.clone()).collect();

    merge_content_report(&mut m, "filtered-collections", "audit-run-filtered");
    for id in &prior {
        assert_eq!(
            m.entry(id).unwrap().state,
            FindingLifecycle::Open,
            "a scoped rerun must not fix {id}"
        );
    }

    let mut changed_policy = content_report("policy-findings");
    changed_policy.policy_digest = "f".repeat(64);
    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-new-policy", changed_policy),
    ));
    for id in &prior {
        assert_eq!(
            m.entry(id).unwrap().state,
            FindingLifecycle::Open,
            "a policy-population change must not fix {id}"
        );
    }
}

#[test]
fn overlapping_scoped_rows_merge_populations_without_duplicate_keys() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "policy-findings", "audit-run-global");
    let full_count = content_rows(&m).len();
    assert!(full_count > 0);

    let mut scoped = content_report("policy-findings");
    scoped.scope.type_name = ScopeType::SourceCollectionAndMappedPoetry;
    scoped.scope.totals = ScopeTotals::Scoped;
    scoped.scope.collections = Some(vec!["alpha".into()]);
    scoped.collection_filter = vec!["alpha".into()];
    let mut clean_scoped = scoped.clone();
    scrub_content_findings(&mut clean_scoped);

    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-scoped", scoped),
    ));
    let rows = content_rows(&m);
    assert_eq!(rows.len(), full_count, "overlapping rows duplicated");
    let unique: BTreeSet<_> = rows.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(unique.len(), rows.len());
    let missing = content_row(&m, "content_audit_missing_coverage");
    let detail = missing.af.finding.evidence.detail.as_ref().unwrap();
    assert_eq!(detail["run_id"], "audit-run-scoped");
    assert_ne!(
        detail["population"]["key"], detail["latest_population"]["key"],
        "the scoped observation must not rewrite the row's lifecycle population"
    );

    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-scoped-clean", clean_scoped),
    ));
    assert!(
        content_rows(&m)
            .iter()
            .all(|e| e.state == FindingLifecycle::Open),
        "exact-match population semantics are conservative: a scoped clean report must not fix the original unfiltered rows"
    );
}

#[test]
fn failed_content_audit_evidence_leaves_existing_rows_untouched() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    let before: Vec<_> = content_rows(&m)
        .iter()
        .map(|e| (e.id.clone(), e.state))
        .collect();

    m.merge_content_audit(ContentAuditEvidence::failed(
        "audit-run-2",
        "usage error before a report was produced",
    ));
    let after: Vec<_> = content_rows(&m)
        .iter()
        .map(|e| (e.id.clone(), e.state))
        .collect();
    assert_eq!(before, after);
}

#[test]
fn canonical_content_audit_ids_survive_source_path_renames() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    let before: BTreeSet<_> = content_rows(&m).iter().map(|e| e.id.clone()).collect();

    let mut renamed = content_report("policy-findings");
    for (i, record) in renamed.records.iter_mut().enumerate() {
        record.source_path = format!("renamed/{i}.md");
        for detail in &mut record.malformed_unit_details {
            detail.source_path = format!("renamed/{i}.md");
        }
    }
    for missing in &mut renamed.missing_coverage {
        missing.source_path = format!("renamed/{}.md", missing.owner);
    }
    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-2", renamed),
    ));

    let after: BTreeSet<_> = content_rows(&m).iter().map(|e| e.id.clone()).collect();
    assert_eq!(before, after);
    assert!(
        content_rows(&m)
            .iter()
            .all(|e| e.state == FindingLifecycle::Open)
    );
}

#[test]
fn unattributed_malformed_unit_rows_do_not_use_source_path_identity() {
    let mut first = content_report("policy-findings");
    let record = first
        .records
        .iter_mut()
        .find(|r| r.id.as_deref() == Some("haikus/hai-malformed-unit"))
        .unwrap();
    record.id = None;
    record.source_path = "before/malformed.md".into();
    for detail in &mut record.malformed_unit_details {
        detail.source_path = "before/malformed.md".into();
    }
    let mut renamed = first.clone();
    let record = renamed
        .records
        .iter_mut()
        .find(|r| r.id.is_none() && !r.malformed_unit_details.is_empty())
        .unwrap();
    record.source_path = "after/malformed.md".into();
    for detail in &mut record.malformed_unit_details {
        detail.source_path = "after/malformed.md".into();
    }

    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-1", first),
    ));
    let before = content_row(&m, "content_audit_malformed_unit").id.clone();
    assert_eq!(
        content_row(&m, "content_audit_malformed_unit")
            .af
            .finding
            .subject
            .stable
            .0,
        "boris-content-audit:unattributed"
    );

    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-2", renamed),
    ));
    assert_eq!(content_row(&m, "content_audit_malformed_unit").id, before);
}

#[test]
fn unattributed_content_audit_rows_disclose_evidence_without_page_links() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    let mut snap = ProjectSnapshot::default();
    snap.pages.push(PageRecord {
        path: "lorelog/unclosed.md".into(),
        id: "lorelog/unclosed.md".into(),
        explicit_id: true,
        ..PageRecord::default()
    });
    m.load(&snap);
    merge_content_report(&mut m, "malformed-record", "audit-run-1");

    let row = content_row(&m, "content_audit_exception_malformed_record");
    assert_eq!(
        row.af.finding.subject.stable.0,
        "boris-content-audit:unattributed"
    );
    assert_eq!(
        row.af.finding.evidence.detail.as_ref().unwrap()["attribution"],
        "unattributed"
    );
    assert!(m.link(&row.id).is_none());
}

#[test]
fn canonical_content_audit_rows_link_only_to_one_explicit_page_id() {
    let page = |path: &str, explicit: bool| PageRecord {
        path: path.into(),
        id: "lorelog/missing".into(),
        explicit_id: explicit,
        ..PageRecord::default()
    };
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "policy-findings", "audit-run-1");
    let key = content_row(&m, "content_audit_missing_coverage").id.clone();

    let mut snap = ProjectSnapshot::default();
    snap.pages.push(page("lorelog/missing.md", false));
    m.load(&snap);
    assert!(
        m.link(&key).is_none(),
        "fallback path-stem ids are not durable"
    );

    snap.pages[0].explicit_id = true;
    m.load(&snap);
    assert_eq!(
        m.link(&key),
        Some(Link {
            module: crate::modules::pages::ID,
            key: "lorelog/missing.md".into(),
            label: "Open source page".into(),
        })
    );

    snap.pages.push(page("lorelog/duplicate.md", true));
    m.load(&snap);
    assert!(
        m.link(&key).is_none(),
        "a duplicated id has no honest target"
    );
}

#[test]
fn overlapping_content_audit_surfaces_do_not_duplicate_findings() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "duplicate-id", "audit-run-1");
    let rows = content_rows(&m);
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|e| e.af.finding.code.starts_with("content_audit_exception_"))
    );
    assert!(
        rows.iter()
            .all(|e| !e.af.finding.code.starts_with("content_audit_alignment_"))
    );
    assert!(
        rows.iter()
            .all(|e| e.af.finding.code != "content_audit_coverage_ambiguous_mapping")
    );
    assert!(
        rows.iter()
            .any(|e| e.af.finding.code == "content_audit_exception_ambiguous_mapping")
    );
    let unique: BTreeSet<_> = rows.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(unique.len(), rows.len());
}

#[test]
fn delta_rows_annotate_current_findings_without_parallel_delta_findings() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "delta/result", "audit-run-2");
    let rows = content_rows(&m);
    assert_eq!(rows.len(), 1);
    let row = content_row(&m, "content_audit_missing_coverage");
    let detail = row.af.finding.evidence.detail.as_ref().unwrap();
    assert_eq!(detail["delta_basis"]["present"], true);
    assert_eq!(detail["delta_basis"]["previous_schema_version"], 1);
    let delta_rows = detail["delta_rows"].as_array().unwrap();
    assert!(
        delta_rows
            .iter()
            .any(|r| r["kind"] == "coverage_changed" && r["record_id"] == "lorelog/llg-100")
    );
    assert!(rows.iter().all(|e| !e.af.finding.code.contains("delta")));

    let mut mismatched = content_report("delta/result");
    mismatched.delta.as_mut().unwrap().previous_policy_digest = "0".repeat(64);
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    m.merge_content_audit(ContentAuditEvidence::complete(
        ContentAuditCompleteRun::new("audit-run-mismatched-delta", mismatched),
    ));
    let row = content_row(&m, "content_audit_missing_coverage");
    let detail = row.af.finding.evidence.detail.as_ref().unwrap();
    assert_eq!(detail["delta_basis"]["present"], true);
    assert!(
        detail.get("delta_rows").is_none(),
        "a delta from another policy population must not annotate current rows"
    );
}

#[test]
fn a_real_zero_no_policy_report_is_disclosed_as_zero_population() {
    let mut m = AuditModule::new(Box::new(port(Vec::new())), default_ruleset());
    merge_content_report(&mut m, "zero-no-policy", "audit-run-zero");
    let rows = content_rows(&m);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].af.finding.code, "content_audit_empty_population");
    assert!(
        rows[0]
            .af
            .finding
            .evidence
            .summary
            .contains("cannot establish clean content")
    );

    merge_content_report(&mut m, "clean", "audit-run-populated");
    assert_eq!(
        content_row(&m, "content_audit_empty_population").state,
        FindingLifecycle::Open,
        "a policy-population mismatch must not fix even the report-scope disclosure"
    );
}

fn runnable_policy() -> MemoryPolicyPort {
    let mut policy = MemoryPolicyPort {
        state: PolicyFileState::Present { bytes: 2 },
        ..MemoryPolicyPort::default()
    };
    policy.control.tool = ContentAuditToolState::Ready {
        source: "test override".into(),
    };
    policy
}

#[test]
fn content_audit_commands_expose_truthful_enablement_and_start_a_job() {
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(runnable_policy()),
    );
    let commands = m.commands();
    assert_eq!(
        commands
            .iter()
            .find(|c| c.id == RUN_CONTENT_AUDIT)
            .unwrap()
            .disabled,
        None
    );
    assert_eq!(
        commands
            .iter()
            .find(|c| c.id == OPEN_CONTENT_AUDIT_REPORT)
            .unwrap()
            .disabled
            .as_deref(),
        Some("complete a content audit first")
    );

    let intents = m.run(RUN_CONTENT_AUDIT);
    let job = intents
        .iter()
        .find_map(|intent| match intent {
            Intent::RunContentAudit(job) => Some(job),
            _ => None,
        })
        .expect("run command emits one shell-owned job");
    assert!(job.collections.is_empty());
    assert!(job.quiet);
    assert!(
        m.commands()
            .iter()
            .find(|c| c.id == RUN_CONTENT_AUDIT)
            .unwrap()
            .disabled
            .as_deref()
            .is_some_and(|why| why.contains("already running"))
    );
    assert_eq!(
        m.commands()
            .iter()
            .find(|c| c.id == CANCEL_CONTENT_AUDIT)
            .unwrap()
            .disabled,
        None
    );
}

#[test]
fn scoped_content_audit_dialog_starts_a_collection_filtered_job() {
    let mut m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(runnable_policy()),
    );
    let intents = m.run(RUN_CONTENT_AUDIT_SCOPED);
    assert!(intents.iter().any(
        |intent| matches!(intent, Intent::Dialog(spec) if spec.id == CONTENT_AUDIT_COLLECTIONS)
    ));
    let mut values = std::collections::BTreeMap::new();
    values.insert(
        "collections".to_string(),
        crate::dialog::Value::Text("haikus, lorelog".into()),
    );
    let intents = m.answer(
        CONTENT_AUDIT_COLLECTIONS,
        &DialogAnswer {
            action: Some("run".into()),
            values,
            ..DialogAnswer::default()
        },
    );
    let job = intents
        .iter()
        .find_map(|intent| match intent {
            Intent::RunContentAudit(job) => Some(job),
            _ => None,
        })
        .expect("accepted dialog starts the scoped job");
    assert_eq!(job.collections, vec!["haikus", "lorelog"]);
}

#[test]
fn missing_policy_disables_content_audit_with_the_zero_population_boundary() {
    let mut policy = runnable_policy();
    policy.state = PolicyFileState::Absent;
    let m = AuditModule::with_policy(
        Box::new(port(Vec::new())),
        default_ruleset(),
        Box::new(policy),
    );
    let why = m
        .commands()
        .into_iter()
        .find(|c| c.id == RUN_CONTENT_AUDIT)
        .unwrap()
        .disabled
        .unwrap();
    assert!(why.contains("without a policy nothing is audited"));
}
