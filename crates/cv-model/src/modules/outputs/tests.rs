use super::*;
use crate::module::PageRecord;
use crate::modules::activity::tests::env;
use cv_core::events::engine::BuildPhase;

fn out(path: &str, kind: &str, sha: &str) -> OutputRecord {
    OutputRecord {
        path: path.into(),
        kind: kind.into(),
        producer: "p".into(),
        status: "committed".into(),
        sha256: sha.into(),
        bytes: 10,
        ..Default::default()
    }
}

fn snap() -> ProjectSnapshot {
    ProjectSnapshot {
        epoch: 4,
        compiler: Some("boris/2026.12.0".into()),
        target: Some("default".into()),
        outputs: vec![
            out("index.html", "html-page", "a"),
            out("llms.txt", "llms", "b"),
            out("_boris/proof/checks.json", "proof-checks", "c"),
            out("_boris/search/search-index.json", "rendered-search", "d"),
            out("rss.xml", "feed", "e"),
            out("sitemap.xml", "sitemap", "f"),
            out(".boris/graph.json", "ir", "g"),
        ],
        pages: vec![PageRecord {
            path: "index.md".into(),
            output: Some("index.html".into()),
            ..Default::default()
        }],
        ir_graph: None,
        last_publish: None,
        artifact_root: None,
        ..Default::default()
    }
}

#[test]
fn classes_are_mailboxes_and_empty_ones_are_disclosed() {
    let mut m = OutputsModule::default();
    m.load(&snap());
    let nav = m.nav().items;
    assert_eq!(nav.len(), 1 + CLASSES.len());
    for (k, n) in [
        ("ir", 1),
        ("llms", 1),
        ("rss", 1),
        ("sitemap", 1),
        ("proof", 1),
        ("search", 1),
        ("dist", 1),
        ("rag", 0),
        ("context", 0),
    ] {
        assert_eq!(m.list_len(Some(k)), n, "{k}");
    }
}

#[test]
fn provenance_and_freshness_vs_last_publish() {
    let mut s = snap();
    let mut m = OutputsModule::default();
    m.load(&s);
    let f = |m: &OutputsModule, k: &str, f: &str| {
        m.inspector(k)
            .fields
            .into_iter()
            .find(|(n, _)| n == f)
            .unwrap()
            .1
    };
    assert_eq!(f(&m, "index.html", "fresh"), "never published");
    assert_eq!(f(&m, "index.html", "compiler"), "boris/2026.12.0");
    assert_eq!(f(&m, "index.html", "profile"), "default");
    assert_eq!(f(&m, "index.html", "snapshot"), "epoch 4");
    assert_eq!(m.inspector("index.html").lists[0].1, ["index.md"]);
    s.last_publish = Some(PublishMark {
        label: "pub-1".into(),
        hashes: [
            ("index.html".to_string(), "a".to_string()),
            ("llms.txt".to_string(), "old".to_string()),
        ]
        .into(),
    });
    m.load(&s);
    assert_eq!(f(&m, "index.html", "fresh"), "as published");
    assert_eq!(f(&m, "llms.txt", "fresh"), "changed since publish");
    assert_eq!(f(&m, "rss.xml", "fresh"), "new since publish");
    m.ingest(&env(
        1,
        EngineEvent::BuildFailed {
            phase: BuildPhase::Rebuild,
            diagnostics: vec![],
            recoverable: true,
        },
    ));
    assert_eq!(m.row(Some("dist"), 0).tone, Tone::Warn);
    let source = m.link("index.html").unwrap();
    assert_eq!(source.key, "index.md");
    assert_eq!(source.label, "Reveal source page");
    let rows = m.attr_rows();
    assert_eq!(rows.len(), 7);
    assert!(
        rows.iter()
            .all(|r| r.noun.kind.as_str() == noun_kind::OUTPUT)
    );
}

fn serve(m: &mut OutputsModule) {
    m.ingest(&env(
        2,
        EngineEvent::ServeStarted {
            url: "http://127.0.0.1:45013/".into(),
            helper: "http://127.0.0.1:45013/__boris/".into(),
            port: 45013,
        },
    ));
}

#[test]
fn serve_started_enables_browser_actions_for_the_site_and_selected_html() {
    let mut m = OutputsModule::default();
    m.load(&snap());
    m.select(Some("index.html"));
    let before = m.commands();
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|c| c.disabled.is_some()));

    serve(&mut m);
    let after = m.commands();
    assert!(after.iter().all(|c| c.disabled.is_none()), "{after:?}");
    assert_eq!(
        m.run(OPEN_SITE),
        vec![
            Intent::OpenUrl("http://127.0.0.1:45013/__boris/".into()),
            Intent::outcome("Opening the built site with live reload…")
        ]
    );
    assert_eq!(
        m.run(OPEN_OUTPUT),
        vec![
            Intent::OpenUrl("http://127.0.0.1:45013/index.html".into()),
            Intent::outcome("Opening index.html in your browser…")
        ]
    );
    let reading = m.reading("index.html");
    let live = reading
        .lines
        .iter()
        .find(|l| l.label.as_deref() == Some("live preview"))
        .expect("serve preview is disclosed");
    assert_eq!(live.text, "http://127.0.0.1:45013/__boris/");
    let output = reading
        .lines
        .iter()
        .find(|l| l.label.as_deref() == Some("output url"))
        .expect("selected output URL is disclosed");
    assert_eq!(output.text, "http://127.0.0.1:45013/index.html");
}

#[test]
fn html_rows_expose_open_in_browser_with_the_same_enablement_as_the_command() {
    let mut m = OutputsModule::default();
    m.load(&snap());
    let before = m.row_actions("index.html");
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].id, OPEN_OUTPUT);
    assert_eq!(before[0].title, "Open in browser");
    assert_eq!(
        before[0].disabled.as_deref(),
        Some("Boris serve is not live for this watch session")
    );
    assert!(m.row_actions("llms.txt").is_empty());
    assert!(m.row_actions("missing.html").is_empty());

    serve(&mut m);
    m.select(Some("index.html"));
    let after = m.row_actions("index.html");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].disabled, None);
    let command = m
        .commands()
        .into_iter()
        .find(|c| c.id == OPEN_OUTPUT)
        .unwrap();
    assert_eq!(after[0].disabled, command.disabled);
}

#[test]
fn serve_urls_must_be_the_loopback_contract_before_they_are_opened() {
    for host in ["127.0.0.1", "localhost", "[::1]"] {
        assert!(loopback_url(&format!("http://{host}:45013/"), 45013, ""));
    }
    for (url, helper, port) in [
        (
            "https://127.0.0.1:45013/",
            "http://127.0.0.1:45013/__boris/",
            45013,
        ),
        (
            "http://127.0.0.1:45013/",
            "https://127.0.0.1:45013/__boris/",
            45013,
        ),
        (
            "http://example.com:45013/",
            "http://example.com:45013/__boris/",
            45013,
        ),
        ("http://127.0.0.1:45013/", "http://127.0.0.1:45013/", 45013),
        (
            "http://127.0.0.1:45013/?x=1",
            "http://127.0.0.1:45013/__boris/",
            45013,
        ),
        (
            "http://127.0.0.1:45013/",
            "http://127.0.0.1:45013/__boris/",
            45014,
        ),
        (
            "http://127.0.0.1:45013/",
            "http://127.0.0.1:45013/__boris/",
            0,
        ),
    ] {
        let mut m = OutputsModule::default();
        m.load(&snap());
        m.select(Some("index.html"));
        m.ingest(&env(
            2,
            EngineEvent::ServeStarted {
                url: url.into(),
                helper: helper.into(),
                port,
            },
        ));
        assert!(
            m.commands().iter().all(|c| c.disabled.is_some()),
            "serve facts must not become browser intents: url={url} helper={helper} port={port}"
        );
        assert_eq!(
            m.run(OPEN_SITE),
            vec![Intent::outcome(
                "Boris serve is not live for this watch session"
            )]
        );
    }
}

#[test]
fn output_urls_use_only_paths_boris_serve_can_answer() {
    assert_eq!(
        output_url("http://127.0.0.1:1/", "guides/getting-started.html"),
        Some("http://127.0.0.1:1/guides/getting-started.html".into())
    );
    for path in [
        "../index.html",
        "/index.html",
        "a//b.html",
        "a/./b.html",
        "guides/a page/index.html",
        "guides/café.html",
        "guides/100%.html",
        "foo..bar.html",
        "guides/foo..bar/index.html",
    ] {
        assert_eq!(output_url("http://127.0.0.1:1/", path), None, "{path}");
    }
}

#[test]
fn unservable_html_output_is_disabled_instead_of_opening_a_not_found_url() {
    let mut s = snap();
    s.outputs.push(out("guides/café.html", "html-page", "u"));
    let mut m = OutputsModule::default();
    m.load(&s);
    serve(&mut m);
    m.select(Some("guides/café.html"));
    let open = m
        .commands()
        .into_iter()
        .find(|c| c.id == OPEN_OUTPUT)
        .unwrap();
    assert_eq!(
        open.disabled.as_deref(),
        Some("selected output cannot be served by Boris preview")
    );
    assert_eq!(
        m.row_actions("guides/café.html")[0].disabled.as_deref(),
        Some("selected output cannot be served by Boris preview")
    );
    assert_eq!(
        m.run(OPEN_OUTPUT),
        vec![Intent::outcome(
            "guides/café.html cannot be opened through Boris serve"
        )]
    );
}

#[test]
fn non_html_outputs_and_watch_endings_do_not_offer_output_opening() {
    let mut m = OutputsModule::default();
    m.load(&snap());
    serve(&mut m);
    m.select(Some("llms.txt"));
    let open = m
        .commands()
        .into_iter()
        .find(|c| c.id == OPEN_OUTPUT)
        .unwrap();
    assert_eq!(
        open.disabled.as_deref(),
        Some("selected output is not an HTML page")
    );
    assert_eq!(
        m.run(OPEN_OUTPUT),
        vec![Intent::outcome("selected output is not an HTML page")]
    );

    m.ingest(&env(
        3,
        EngineEvent::WatchSessionEnded {
            reason: cv_core::events::engine::WatchEndReason::Killed,
            exit: None,
        },
    ));
    assert!(
        m.commands().iter().all(|c| c.disabled.is_some()),
        "watch end retires the serve URL"
    );
}
