use super::*;
fn compiler_diag(code: &str, path: &str, build: u64) -> cv_core::diagnostic::Diagnostic {
    cv_core::diagnostic::Diagnostic {
        code: code.into(),
        severity: cv_core::diagnostic::Severity::Error,
        span: Some(cv_core::diagnostic::Span {
            path: path.into(),
            start: 0,
            end: 1,
            line: 3,
            col: 1,
        }),
        message: format!("{code} happened"),
        build_version: Some(cv_core::events::BuildId(format!("b{build}"))),
    }
}

fn failed_with(n: u64, diagnostics: Vec<cv_core::diagnostic::Diagnostic>) -> Envelope {
    env(
        n,
        EngineEvent::BuildFailed {
            phase: BuildPhase::Rebuild,
            diagnostics,
            recoverable: true,
        },
    )
}

#[test]
fn compiler_diagnostics_are_rows_with_stable_identity_freshness_and_page_links() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    let d = compiler_diag("EFRONTMATTER", "index.md", 2);
    assert!(m.ingest(&failed_with(2, vec![d.clone()])));
    let row = m
        .entries()
        .iter()
        .find(|e| e.af.pack == COMPILER_PACK)
        .unwrap();
    let key = row.id.clone();
    assert_eq!(row.diagnostic.as_ref(), Some(&d));
    assert_eq!(row.af.finding.evidence.summary, d.message);
    assert_eq!(row.af.finding.subject.stable.0, "index");
    assert_eq!(
        m.link(&key).map(|l| (l.module, l.key)),
        Some((crate::modules::pages::ID, "index.md".into()))
    );
    assert!(m.badge().is_some());

    m.ingest(&failed_with(2, vec![d.clone()]));
    assert_eq!(
        m.entries()
            .iter()
            .filter(|e| e.af.pack == COMPILER_PACK)
            .count(),
        1,
        "the same diagnostic coalesces across rebuilds"
    );
    assert_eq!(
        m.entries()
            .iter()
            .find(|e| e.af.pack == COMPILER_PACK)
            .unwrap()
            .id,
        key
    );

    m.ingest(&failed_with(3, vec![]));
    let row = m
        .entries()
        .iter()
        .find(|e| e.af.pack == COMPILER_PACK)
        .unwrap();
    assert_eq!(row.state, FindingLifecycle::Open);
    assert!(
        m.row(Some("open"), m.index_of_key(Some("open"), &key).unwrap())
            .badge
            .is_some_and(|chip| chip.text.contains("stale"))
    );

    m.ingest(&built(4));
    let row = m
        .entries()
        .iter()
        .find(|e| e.af.pack == COMPILER_PACK)
        .unwrap();
    assert_eq!(row.state, FindingLifecycle::Fixed);

    let mut reemitted = compiler_diag("EFRONTMATTER", "index.md", 5);
    reemitted.message = d.message.clone();
    m.ingest(&failed_with(5, vec![reemitted]));
    let row = m
        .entries()
        .iter()
        .find(|e| e.af.pack == COMPILER_PACK)
        .unwrap();
    assert_eq!(row.id, key, "build ids are freshness, not dedup identity");
    assert_eq!(row.state, FindingLifecycle::Open);
    assert_eq!(
        row.diagnostic
            .as_ref()
            .and_then(|d| d.build_version.as_ref()),
        Some(&cv_core::events::BuildId("b5".into()))
    );
    let attrs = m
        .attr_rows()
        .into_iter()
        .find(|row| {
            row.noun.stable.0 == row.noun.stable.0
                && row.fields["pack"] == cv_core::id::AttrValue::Text(COMPILER_PACK.into())
        })
        .unwrap();
    assert_eq!(
        attrs.fields["build"],
        cv_core::id::AttrValue::Text("b5".into())
    );
    assert_eq!(attrs.fields["fresh"], cv_core::id::AttrValue::Bool(true));
}

#[test]
fn audit_rows_expose_uniform_attribute_projections() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    m.ingest(&failed_with(
        2,
        vec![compiler_diag("EDUPLICATEID", "index.md", 2)],
    ));
    let rows = m.attr_rows();
    assert!(rows.len() > 1);
    assert!(rows.iter().all(|row| {
        for field in [
            "code",
            "pack",
            "severity",
            "status",
            "lifecycle",
            "tier",
            "subject",
            "summary",
            "blocking",
            "stale",
            "fresh",
        ] {
            assert!(row.fields.contains_key(field), "missing {field}");
        }
        true
    }));
    let diagnostic = rows
        .iter()
        .find(|row| row.fields["pack"] == cv_core::id::AttrValue::Text(COMPILER_PACK.into()))
        .unwrap();
    assert_eq!(
        diagnostic.fields["path"],
        cv_core::id::AttrValue::Text("index.md".into())
    );
    assert_eq!(
        diagnostic.fields["build"],
        cv_core::id::AttrValue::Text("b2".into())
    );
    assert_eq!(
        diagnostic.noun.kind.as_str(),
        cv_core::id::noun_kind::DIAGNOSTIC
    );
    assert!(
        rows.iter()
            .any(|row| row.noun.kind.as_str() == cv_core::id::noun_kind::FINDING)
    );
}

fn filter_answer(save: bool) -> DialogAnswer {
    let mut values = BTreeMap::new();
    values.insert("field".into(), crate::dialog::Value::Choice("pack".into()));
    values.insert("op".into(), crate::dialog::Value::Choice("=".into()));
    values.insert(
        "value".into(),
        crate::dialog::Value::Text(COMPILER_PACK.into()),
    );
    values.insert("name".into(), crate::dialog::Value::Text("Compiler".into()));
    values.insert("save".into(), crate::dialog::Value::Toggle(save));
    DialogAnswer {
        action: Some("add".into()),
        values,
        ..Default::default()
    }
}

#[test]
fn saved_bounded_conjunction_filters_create_apply_and_delete_smart_mailboxes() {
    let mut m = module(vec![]);
    m.ingest(&built(1));
    m.ingest(&failed_with(
        2,
        vec![compiler_diag("EFRONTMATTER", "index.md", 2)],
    ));
    let intents = m.answer(FILTER_BUILD, &filter_answer(true));
    assert!(
        intents.iter().any(
            |i| matches!(i, Intent::Outcome(text) if text.contains("saved smart mailbox Compiler"))
        ),
        "{intents:?}"
    );
    let nav_key = filter_view_key(&StableId("filter-1".into()));
    assert!(m.nav().items.iter().any(|item| item.key == nav_key));
    assert_eq!(m.list_len(Some(&nav_key)), 1);
    let key = m.row(Some(&nav_key), 0).key;
    assert_eq!(m.entry(&key).unwrap().af.pack, COMPILER_PACK);

    let mut values = BTreeMap::new();
    values.insert(
        crate::dialog::CHOICE.into(),
        crate::dialog::Value::Choice("filter-1".into()),
    );
    let apply = DialogAnswer {
        action: Some("apply".into()),
        values: values.clone(),
        ..Default::default()
    };
    assert!(
        m.answer(FILTER_APPLY, &apply)
            .iter()
            .any(|i| matches!(i, Intent::Reveal { module, nav, .. } if module == ID && nav.as_deref() == Some(nav_key.as_str())))
    );

    let delete = DialogAnswer {
        action: Some("delete".into()),
        values,
        ..Default::default()
    };
    assert!(
        m.answer(FILTER_DELETE, &delete)
            .iter()
            .any(|i| matches!(i, Intent::Outcome(text) if text.contains("deleted smart mailbox")))
    );
    assert!(!m.nav().items.iter().any(|item| item.key == nav_key));
}

#[test]
fn saved_filters_loaded_from_the_port_survive_restart() {
    use cv_core::store::{Op, Predicate, SmartFilter, Term};
    let filter = SmartFilter {
        id: StableId("filter-7".into()),
        name: "Compiler".into(),
        predicate: Predicate {
            conj: vec![Term {
                field: "pack".into(),
                op: Op::Eq,
                value: cv_core::id::AttrValue::Text(COMPILER_PACK.into()),
            }],
        },
    };
    let mut port = port(vec![]);
    port.filters = vec![filter];
    let mut m = AuditModule::new(Box::new(port), default_ruleset());
    m.load(&snap());
    m.ingest(&failed_with(
        1,
        vec![compiler_diag("EFRONTMATTER", "index.md", 1)],
    ));
    assert_eq!(
        m.list_len(Some(&filter_view_key(&StableId("filter-7".into())))),
        1
    );
}

#[test]
fn saved_conjunctions_reevaluate_freshness_as_builds_arrive() {
    use cv_core::store::{Op, Predicate, SmartFilter, Term};
    let filter = SmartFilter {
        id: StableId("filter-fresh".into()),
        name: "Fresh compiler".into(),
        predicate: Predicate {
            conj: vec![
                Term {
                    field: "pack".into(),
                    op: Op::Eq,
                    value: cv_core::id::AttrValue::Text(COMPILER_PACK.into()),
                },
                Term {
                    field: "fresh".into(),
                    op: Op::Eq,
                    value: cv_core::id::AttrValue::Bool(true),
                },
            ],
        },
    };
    let mut port = port(vec![]);
    port.filters = vec![filter];
    let mut m = AuditModule::new(Box::new(port), default_ruleset());
    m.load(&snap());
    let nav = filter_view_key(&StableId("filter-fresh".into()));
    m.ingest(&failed_with(
        1,
        vec![compiler_diag("EFRONTMATTER", "index.md", 1)],
    ));
    assert_eq!(m.list_len(Some(&nav)), 1);
    m.ingest(&failed_with(2, vec![]));
    assert_eq!(
        m.list_len(Some(&nav)),
        1,
        "empty view keeps one placeholder"
    );
    assert_eq!(m.row(Some(&nav), 0).key, format!("empty-filter:{nav}"));
}
