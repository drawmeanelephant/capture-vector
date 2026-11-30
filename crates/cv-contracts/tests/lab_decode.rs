//! `cv_contracts::lab` against the captured lab runs in
//! `fixtures/captures/lab/`. Captures only; the error cases edit a
//! captured document in memory.

use cv_contracts::FormatKey;
use cv_contracts::lab::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn lab_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/captures/lab")
}

fn modes() -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(lab_root())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Every `.json` under `<mode>/out/`, as (`/`-separated rel, bytes).
fn documents(mode: &str) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let rel = format!("{prefix}{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                walk(&e.path(), &format!("{rel}/"), out);
            } else if rel.ends_with(".json") {
                out.push((rel, std::fs::read(e.path()).unwrap()));
            }
        }
    }
    let mut v = Vec::new();
    walk(&lab_root().join(mode).join("out"), "", &mut v);
    v.sort();
    v
}

fn read(mode: &str, rel: &str) -> Vec<u8> {
    std::fs::read(lab_root().join(mode).join("out").join(rel)).unwrap()
}

fn decode(mode: &str, rel: &str) -> Document {
    Document::decode(rel, &read(mode, rel)).unwrap_or_else(|e| panic!("{mode}/{rel}: {e}"))
}

fn report(mode: &str) -> Report {
    match decode(mode, "report.json") {
        Document::Report(r) => r,
        other => panic!("{other:?}"),
    }
}

fn key_of(doc: &Document) -> Option<FormatKey> {
    let (f, v, table) = match doc {
        Document::Report(r) => return r.key().versioned(),
        Document::Inventory(i) => {
            let (f, v) = match i {
                Inventory::Hugo(i) => (&i.format, i.schema_version),
                Inventory::Jekyll(i) => (&i.format, i.schema_version),
                Inventory::Ghost(i) => (&i.format, i.schema_version),
                Inventory::MkDocs(i) => (&i.format, i.schema_version),
                Inventory::Mastodon(i) => (&i.format, i.schema_version),
                Inventory::Atproto(_) => return None,
                Inventory::Tinderbox(i) => (&i.format, i.schema_version),
                Inventory::Substack(i) => (&i.format, i.schema_version),
                Inventory::Enex(i) => (&i.format, i.schema_version),
            };
            (f, v, INVENTORIES)
        }
        Document::PageProvenance(p) => (&p.format, p.schema_version, PAGE_PROVENANCE),
        Document::ProvenanceManifest(p) => (&p.format, p.schema_version, PROVENANCE_MANIFESTS),
        Document::MastodonProvenanceManifest(p) => {
            (&p.format, p.schema_version, MASTODON_PROVENANCE_MANIFESTS)
        }
        Document::MkDocsProvenanceManifest(p) => {
            (&p.format, p.schema_version, MKDOCS_PROVENANCE_MANIFESTS)
        }
        Document::AtprotoProvenance(_) => return None,
        Document::Redirects(r) => (&r.format, r.schema_version, REDIRECTS),
        Document::MediaManifest(m) => (&m.format, m.schema_version, MEDIA_MANIFESTS),
        Document::InstagramMediaManifest(m) => (&m.format, m.schema_version, MEDIA_MANIFESTS),
        Document::NotionMediaManifest(m) => (&m.format, m.schema_version, MEDIA_MANIFESTS),
        Document::AttachmentsManifest(a) => (&a.format, a.schema_version, ATTACHMENTS_MANIFESTS),
        Document::LinkAudit(l) => (&l.format, l.schema_version, LINK_AUDITS),
        Document::FrontmatterReview(r) => (&r.format, r.schema_version, FRONTMATTER_REVIEWS),
        Document::AssetFilenameManifest(m) => {
            (&m.format, m.schema_version, ASSET_FILENAME_MANIFESTS)
        }
        Document::AssetFilenameRewriteManifest(m) => (
            &m.format,
            m.schema_version,
            ASSET_FILENAME_REWRITE_MANIFESTS,
        ),
    };
    Some(
        *table
            .iter()
            .find(|k| k.format == f && k.schema_version == v)
            .unwrap(),
    )
}

#[test]
fn every_captured_lab_document_decodes_through_a_mirror() {
    let modes = modes();
    assert!(modes.len() >= 12, "{modes:?}");
    for mode in &modes {
        let docs = documents(mode);
        assert!(!docs.is_empty(), "{mode} captured no JSON");
        for (rel, bytes) in docs {
            Document::decode(&rel, &bytes).unwrap_or_else(|e| panic!("{mode}/{rel}: {e}"));
        }
    }
}

#[test]
fn every_mirrored_format_key_is_backed_by_a_capture() {
    let mut seen = BTreeSet::new();
    for mode in modes() {
        for (rel, bytes) in documents(&mode) {
            if let Some(k) = key_of(&Document::decode(&rel, &bytes).unwrap()) {
                seen.insert((
                    rel.split('/').next().unwrap().to_string(),
                    k.format,
                    k.schema_version,
                ));
            }
        }
    }
    let tables: [(&str, &[FormatKey]); 11] = [
        ("report.json", REPORTS),
        ("inventory.json", INVENTORIES),
        ("provenance", PAGE_PROVENANCE),
        ("provenance_manifest.json", PROVENANCE_MANIFESTS),
        ("provenance_manifest.json", MASTODON_PROVENANCE_MANIFESTS),
        ("provenance_manifest.json", MKDOCS_PROVENANCE_MANIFESTS),
        ("redirects.json", REDIRECTS),
        ("media_manifest.json", MEDIA_MANIFESTS),
        ("attachments_manifest.json", ATTACHMENTS_MANIFESTS),
        ("link_audit.json", LINK_AUDITS),
        ("frontmatter_review.json", FRONTMATTER_REVIEWS),
    ];
    for (role, table) in tables {
        for k in table {
            assert!(
                seen.contains(&(role.to_string(), k.format, k.schema_version)),
                "{role} {k:?} is mirrored but never captured"
            );
        }
    }
}

#[test]
fn captured_dispositions_use_only_the_four_lab_classes() {
    let mut classes = BTreeSet::new();
    for mode in modes() {
        for (_, bytes) in documents(&mode) {
            // Every `class` / `conversion` value anywhere in the document.
            fn collect(v: &serde_json::Value, out: &mut BTreeSet<String>) {
                match v {
                    serde_json::Value::Object(m) => {
                        for (k, x) in m {
                            if matches!(k.as_str(), "class" | "conversion")
                                && let Some(s) = x.as_str()
                            {
                                out.insert(s.to_string());
                            }
                            collect(x, out);
                        }
                    }
                    serde_json::Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
                    _ => {}
                }
            }
            collect(&serde_json::from_slice(&bytes).unwrap(), &mut classes);
        }
    }
    let parsed: Vec<Disposition> = classes
        .iter()
        .map(|c| serde_json::from_value(serde_json::json!(c)).unwrap())
        .collect();
    assert!(
        parsed.iter().all(|d| !matches!(d, Disposition::Unknown(_))),
        "{classes:?}"
    );
    assert_eq!(
        classes.into_iter().collect::<Vec<_>>(),
        ["exact", "human_review", "transformed", "unsupported"]
    );
}

#[test]
fn every_report_page_row_points_at_a_captured_output() {
    for mode in [
        "hugo",
        "jekyll",
        "ghost",
        "mkdocs",
        "mastodon",
        "substack",
        "enex",
        "obsidian",
        "wordpress",
        "instagram",
        "notion",
        "tinderbox",
    ] {
        let r = report(mode);
        let rows = r.pages();
        assert!(!rows.is_empty(), "{mode}");
        match r.tool_version() {
            Some(version) => assert!(version.starts_with("0."), "{mode}"),
            None => assert_eq!(mode, "mastodon"),
        }
        for row in rows {
            assert!(!row.entity_id.is_empty(), "{mode} {row:?}");
            if let Some(out) = row.output {
                assert!(
                    lab_root().join(mode).join("out").join(out).is_file(),
                    "{mode}: {out} not captured"
                );
            }
        }
    }
}

fn scan_and_emit_summary_rows_match() {
    let Report::Astro(a) = report("astro") else {
        panic!("astro family")
    };
    assert_eq!(a.schema_version, 1);
    assert_eq!(a.summary.inventory_count, a.inventory.len() as u64);
    assert!(a.proposed_entity_accounting_valid);
    assert!(!a.human_review.is_empty());
    let Report::Atproto(at) = report("atproto") else {
        panic!("atproto family")
    };
    assert_eq!(at.tool, format::ATPROTO);
    assert_eq!(at.mode, "atproto");
    assert_eq!(at.emitted, 4);
    assert!(at.review.is_empty());
    let Report::Instagram(i) = report("instagram") else {
        panic!("instagram family")
    };
    assert_eq!(i.schema_version, 3);
    assert_eq!(i.summary.pages, i.pages.len() as u64);
    let Report::Notion(n) = report("notion") else {
        panic!("notion family")
    };
    assert_eq!(n.schema_version, 2);
    assert_eq!(n.summary.pages, n.pages.len() as u64);
    let Report::Tinderbox(t) = report("tinderbox") else {
        panic!("tinderbox family")
    };
    assert_eq!(t.counts.pages_emitted, t.pages.len() as u64);
}

#[test]
fn report_families_decode_with_their_own_keys() {
    let Report::WordPress(wp) = report("wordpress") else {
        panic!("wordpress family")
    };
    assert_eq!(wp.schema_version, 3);
    assert!(wp.source_export.ends_with("/mini-wxr/export.xml"));
    let Report::Jekyll(j) = report("jekyll") else {
        panic!("jekyll family")
    };
    assert_eq!(j.summary.pages, j.pages.len() as u64);
    let counted = [
        Disposition::Exact,
        Disposition::Transformed,
        Disposition::Unsupported,
        Disposition::HumanReview,
    ]
    .map(|d| j.pages.iter().filter(|p| p.class == d).count() as u64);
    let c = j.summary.by_class;
    assert_eq!(
        counted,
        [c.exact, c.transformed, c.unsupported, c.human_review]
    );
    let Report::Hugo(h) = report("hugo") else {
        panic!("hugo family")
    };
    assert_eq!(h.summary.pages_emitted, h.pages.len() as u64);
    assert!(matches!(report("substack"), Report::Substack(_)));
    assert!(matches!(report("enex"), Report::Enex(_)));
    assert!(matches!(report("obsidian"), Report::Obsidian(_)));
    assert!(matches!(report("ghost"), Report::Ghost(_)));
    assert!(matches!(report("mkdocs"), Report::MkDocs(_)));
    assert!(matches!(report("mastodon"), Report::Mastodon(_)));
    scan_and_emit_summary_rows_match();
}

fn assert_instagram_page_local_media() {
    let Report::Instagram(instagram) = report("instagram") else {
        panic!("instagram family")
    };
    let copied: Vec<_> = instagram
        .media_manifest
        .iter()
        .filter(|media| media.content_asset.is_some())
        .collect();
    assert!(!copied.is_empty());
    for media in copied {
        let content_asset = media.content_asset.as_deref().unwrap();
        let reference = media.reference.as_deref().unwrap();
        assert!(content_asset.starts_with("content/"), "{content_asset}");
        assert!(content_asset.contains(".assets/"), "{content_asset}");
        assert!(!reference.starts_with("../"), "{reference}");
        assert!(!reference.contains("/../"), "{reference}");
        assert!(reference.contains(".assets/"), "{reference}");
        if let Some(trunk_asset) = media.trunk_asset.as_deref() {
            assert!(
                trunk_asset.starts_with("content/instagram.assets/"),
                "{trunk_asset}"
            );
        }
    }
    let missing = instagram
        .media_manifest
        .iter()
        .find(|media| media.status == "missing")
        .expect("the pinned capture carries missing media evidence");
    assert!(missing.content_asset.is_none());
    assert!(missing.reference.is_none());
    assert!(missing.trunk_asset.is_none());
    assert!(missing.trunk_reference.is_none());
}

#[test]
fn page_local_media_contract_decodes_as_content_owned_copy_evidence() {
    assert_instagram_page_local_media();

    let Report::Notion(notion) = report("notion") else {
        panic!("notion family")
    };
    let diagram = notion
        .media
        .iter()
        .find(|media| media.source_path.ends_with("diagram.png"))
        .expect("the pinned capture carries shared diagram evidence");
    assert!(diagram.referenced);
    assert!(diagram.copied);
    assert_eq!(diagram.copies.len(), 2);
    for copy in &diagram.copies {
        assert!(copy.copied);
        assert!(
            copy.output_path.starts_with("content/"),
            "{}",
            copy.output_path
        );
        assert!(
            copy.output_path.contains(".assets/"),
            "{}",
            copy.output_path
        );
        assert!(!copy.reference.starts_with("../"), "{}", copy.reference);
        assert!(!copy.reference.contains("/../"), "{}", copy.reference);
    }

    let Report::Obsidian(obsidian) = report("obsidian") else {
        panic!("obsidian family")
    };
    assert_eq!(obsidian.schema_version, 2);
    let attachment = obsidian
        .attachments
        .iter()
        .find(|attachment| attachment.source_path == "Attachments/diagram.png")
        .expect("the pinned capture carries the embedded diagram evidence");
    assert!(attachment.referenced);
    assert!(attachment.copied);
    assert_eq!(attachment.copies.len(), 1);
    let copy = &attachment.copies[0];
    assert_eq!(copy.page_output_path, "content/Embeds.md");
    assert_eq!(
        copy.output_path,
        "content/Embeds.assets/Attachments/diagram.png"
    );
    assert_eq!(copy.reference, "Embeds.assets/Attachments/diagram.png");
    assert!(copy.copied);

    let Document::InstagramMediaManifest(instagram_manifest) =
        decode("instagram", "media_manifest.json")
    else {
        panic!("instagram media manifest")
    };
    assert_eq!(instagram_manifest.schema_version, 2);
    assert!(instagram_manifest.policy.contains("page-local"));
    let Document::NotionMediaManifest(notion_manifest) = decode("notion", "media_manifest.json")
    else {
        panic!("notion media manifest")
    };
    assert_eq!(notion_manifest.schema_version, 2);
    assert_eq!(notion_manifest.entries[0].copies.len(), 2);
    let Document::AttachmentsManifest(obsidian_manifest) =
        decode("obsidian", "attachments_manifest.json")
    else {
        panic!("obsidian attachments manifest")
    };
    assert_eq!(obsidian_manifest.schema_version, 2);
    assert_eq!(obsidian_manifest.entries[0].copies.len(), 1);
}

#[test]
fn scan_only_atproto_and_astro_reports_have_no_page_rows_or_versions() {
    assert!(report("astro").pages().is_empty());
    let atproto = report("atproto");
    assert!(atproto.pages().is_empty());
    assert_eq!(atproto.key().schema_version(), None);
    assert_eq!(atproto.tool_version(), None);

    for (mode, rel) in [
        ("atproto", "report.json"),
        ("atproto-inventory", "inventory.json"),
    ] {
        let v: serde_json::Value = serde_json::from_slice(&read(mode, rel)).unwrap();
        assert!(v.get("format").is_none(), "{mode}/{rel} format");
        assert!(
            v.get("schema_version").is_none(),
            "{mode}/{rel} schema_version"
        );
        assert!(v.get("tool_version").is_none(), "{mode}/{rel} tool_version");
    }
}

#[test]
fn a_schema_version_on_the_unversioned_atproto_shape_is_drift() {
    let bytes = edited("atproto", "report.json", |v| v["schema_version"] = 1.into());
    assert!(matches!(
        Report::decode(&bytes),
        Err(DecodeError::UnsupportedSchemaVersion { found: 1, .. })
    ));
    let bytes = edited("atproto-inventory", "inventory.json", |v| {
        v["schema_version"] = 1.into()
    });
    assert!(matches!(
        Inventory::decode(&bytes),
        Err(DecodeError::UnsupportedSchemaVersion { found: 1, .. })
    ));
}

#[test]
fn inventory_modes_decode_their_inventories() {
    let Document::Inventory(Inventory::Hugo(h)) = decode("hugo-inventory", "inventory.json") else {
        panic!("hugo inventory")
    };
    assert_eq!(h.mode, "inventory");
    let c = h.class_counts;
    assert_eq!(
        c.exact + c.transformed + c.unsupported + c.human_review,
        h.pages.len() as u64
    );
    let Document::Inventory(Inventory::Jekyll(j)) = decode("jekyll-inventory", "inventory.json")
    else {
        panic!("jekyll inventory")
    };
    assert_eq!(j.mode, "inventory");
    assert!(!j.constructs.is_empty());
    for mode in ["substack-inventory", "substack"] {
        assert!(matches!(
            decode(mode, "inventory.json"),
            Document::Inventory(Inventory::Substack(_))
        ));
    }
    for mode in ["enex-inventory", "enex"] {
        let Document::Inventory(enex) = decode(mode, "inventory.json") else {
            panic!("{mode} inventory")
        };
        assert!(!enex.dispositions().is_empty(), "{mode}");
    }
    for (mode, family) in [
        ("ghost-inventory", "ghost"),
        ("mkdocs-inventory", "mkdocs"),
        ("mastodon-inventory", "mastodon"),
    ] {
        let Document::Inventory(i) = decode(mode, "inventory.json") else {
            panic!("{mode} inventory")
        };
        assert!(!i.dispositions().is_empty(), "{mode}");
        assert_eq!(
            key_of(&Document::Inventory(i)).unwrap().format,
            format!("boris-{family}-migration-lab")
        );
    }
    let Document::Inventory(Inventory::Atproto(a)) = decode("atproto-inventory", "inventory.json")
    else {
        panic!("atproto inventory")
    };
    assert_eq!(a.tool, format::ATPROTO);
    assert_eq!(a.repo.records, 6);
    assert!(a.blobs_dir_present);
    let Document::Inventory(Inventory::Tinderbox(t)) =
        decode("tinderbox-inventory", "inventory.json")
    else {
        panic!("tinderbox inventory")
    };
    assert_eq!(t.mode, "inventory");
    assert_eq!(t.notes.len() as u64, t.counts.notes);
    assert_eq!(t.links.len() as u64, t.counts.links);
}

#[test]
fn provenance_decodes_per_page_and_per_run() {
    let Report::Jekyll(j) = report("jekyll") else {
        panic!()
    };
    for page in &j.pages {
        let Document::PageProvenance(p) = decode("jekyll", &page.provenance) else {
            panic!("{}", page.provenance)
        };
        assert_eq!(p.entity_id, page.entity_id);
        assert_eq!(p.class, page.class);
    }
    for mode in ["ghost", "substack", "enex"] {
        let Document::ProvenanceManifest(m) = decode(mode, "provenance_manifest.json") else {
            panic!("{mode}")
        };
        assert!(!m.pages.is_empty(), "{mode}");
    }
    let Document::MastodonProvenanceManifest(m) = decode("mastodon", "provenance_manifest.json")
    else {
        panic!("mastodon")
    };
    assert_eq!(m.pages.len(), 9);
    let Document::MkDocsProvenanceManifest(m) = decode("mkdocs", "provenance_manifest.json") else {
        panic!("mkdocs")
    };
    assert_eq!(m.records.len(), 8);
    let Document::AtprotoProvenance(p) = decode("atproto", "provenance.json") else {
        panic!("atproto provenance")
    };
    assert_eq!(p.format, format::ATPROTO_PROVENANCE);
    assert_eq!(p.pages.len(), 4);
    assert!(p.pages[0].reply_parent_uri.is_none());
}

#[test]
fn utility_modes_decode() {
    let Document::LinkAudit(a) = decode("link-audit", "link_audit.json") else {
        panic!()
    };
    assert!(a.html_files > 0);
    let Document::FrontmatterReview(r) = decode("frontmatter-review", "frontmatter_review.json")
    else {
        panic!()
    };
    assert_eq!(r.schema_version, 2);
    assert_eq!(r.total_unknown_keys, r.field_summaries.len() as u64);
    let dispositions = r.field_summaries.iter().map(|s| &s.disposition).chain(
        r.files
            .iter()
            .flat_map(|f| &f.unknown_keys)
            .map(|k| &k.disposition),
    );
    for d in dispositions {
        assert!(!matches!(d, FieldDisposition::Unknown(_)), "{d:?}");
    }
    assert!(matches!(
        decode("wordpress", "media_manifest.json"),
        Document::MediaManifest(_)
    ));
    assert!(matches!(
        decode("instagram", "media_manifest.json"),
        Document::InstagramMediaManifest(_)
    ));
    assert!(matches!(
        decode("notion", "media_manifest.json"),
        Document::NotionMediaManifest(_)
    ));
    assert!(matches!(
        decode("obsidian", "attachments_manifest.json"),
        Document::AttachmentsManifest(_)
    ));
    assert!(matches!(
        decode("hugo", "redirects.json"),
        Document::Redirects(_)
    ));
}

fn edited(mode: &str, rel: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut v: serde_json::Value = serde_json::from_slice(&read(mode, rel)).unwrap();
    edit(&mut v);
    serde_json::to_vec(&v).unwrap()
}

#[test]
fn an_unknown_schema_version_is_a_typed_error() {
    let bytes = edited("jekyll", "report.json", |v| v["schema_version"] = 2.into());
    match Report::decode(&bytes) {
        Err(DecodeError::UnsupportedSchemaVersion {
            format,
            found,
            supported,
            ..
        }) => {
            assert_eq!(format, format::JEKYLL);
            assert_eq!(found, 2);
            assert_eq!(supported, [1]);
        }
        other => panic!("{other:?}"),
    }
    // WordPress is mirrored at 3 only; its older shapes are not guessed.
    let bytes = edited("wordpress", "report.json", |v| {
        v["schema_version"] = 2.into()
    });
    assert!(matches!(
        Document::decode("report.json", &bytes),
        Err(DecodeError::UnsupportedSchemaVersion { found: 2, .. })
    ));
}

#[test]
fn an_unknown_format_or_file_is_a_typed_error() {
    let bytes = edited("hugo", "report.json", |v| {
        v["format"] = "boris-pelican-migration-lab".into()
    });
    assert!(matches!(
        Report::decode(&bytes),
        Err(DecodeError::UnknownFormat {
            document: "report.json",
            ..
        })
    ));
    // A Hugo id is a known family, but not a link-audit document.
    let hugo = read("hugo", "report.json");
    assert!(matches!(
        Document::decode("link_audit.json", &hugo),
        Err(DecodeError::UnknownFormat { .. })
    ));
    assert!(matches!(
        Document::decode("REPORT.md", b"# Report"),
        Err(DecodeError::UnknownDocument(_))
    ));
}

fn document_to_value(doc: Document) -> serde_json::Value {
    match doc {
        Document::Report(Report::Hugo(v)) => serde_json::to_value(v),
        Document::Report(Report::Jekyll(v)) => serde_json::to_value(v),
        Document::Report(Report::Ghost(v)) => serde_json::to_value(v),
        Document::Report(Report::MkDocs(v)) => serde_json::to_value(v),
        Document::Report(Report::Mastodon(v)) => serde_json::to_value(v),
        Document::Report(Report::Astro(v)) => serde_json::to_value(v),
        Document::Report(Report::Atproto(v)) => serde_json::to_value(v),
        Document::Report(Report::Instagram(v)) => serde_json::to_value(v),
        Document::Report(Report::Notion(v)) => serde_json::to_value(v),
        Document::Report(Report::Tinderbox(v)) => serde_json::to_value(v),
        Document::Report(Report::Substack(v)) => serde_json::to_value(v),
        Document::Report(Report::Enex(v)) => serde_json::to_value(v),
        Document::Report(Report::Obsidian(v)) => serde_json::to_value(v),
        Document::Report(Report::WordPress(v)) => serde_json::to_value(v),
        Document::Report(Report::AssetFilename(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Hugo(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Jekyll(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Ghost(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::MkDocs(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Mastodon(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Atproto(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Tinderbox(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Substack(v)) => serde_json::to_value(v),
        Document::Inventory(Inventory::Enex(v)) => serde_json::to_value(v),
        Document::PageProvenance(v) => serde_json::to_value(v),
        Document::ProvenanceManifest(v) => serde_json::to_value(v),
        Document::MastodonProvenanceManifest(v) => serde_json::to_value(v),
        Document::MkDocsProvenanceManifest(v) => serde_json::to_value(v),
        Document::AtprotoProvenance(v) => serde_json::to_value(v),
        Document::Redirects(v) => serde_json::to_value(v),
        Document::MediaManifest(v) => serde_json::to_value(v),
        Document::InstagramMediaManifest(v) => serde_json::to_value(v),
        Document::NotionMediaManifest(v) => serde_json::to_value(v),
        Document::AttachmentsManifest(v) => serde_json::to_value(v),
        Document::LinkAudit(v) => serde_json::to_value(v),
        Document::FrontmatterReview(v) => serde_json::to_value(v),
        Document::AssetFilenameManifest(v) => serde_json::to_value(v),
        Document::AssetFilenameRewriteManifest(v) => serde_json::to_value(v),
    }
    .unwrap()
}

#[test]
fn nullable_upstream_fields_decode_instead_of_failing() {
    let bytes = edited("hugo", "report.json", |v| {
        v["pages"][0]["source"] = serde_json::Value::Null
    });
    let Report::Hugo(h) = Report::decode(&bytes)
        .unwrap_or_else(|e| panic!("synthesized Hugo section source null did not decode: {e}"))
    else {
        panic!("hugo family")
    };
    assert!(h.pages[0].source.is_none());

    let bytes = edited("instagram", "report.json", |v| {
        v["pages"][0]["timestamp"] = serde_json::Value::Null;
        v["pages"][0]["iso_timestamp"] = serde_json::Value::Null;
        v["media_manifest"][0]["creation_timestamp"] = serde_json::Value::Null;
    });
    let Report::Instagram(i) = Report::decode(&bytes)
        .unwrap_or_else(|e| panic!("undated Instagram rows did not decode: {e}"))
    else {
        panic!("instagram family")
    };
    assert!(i.pages[0].timestamp.is_none());
    assert!(i.pages[0].iso_timestamp.is_none());
    assert!(i.media_manifest[0].creation_timestamp.is_none());
}

#[test]
fn required_nullable_instagram_timestamp_keys_reject_missing() {
    for key in ["timestamp", "iso_timestamp"] {
        let bytes = edited("instagram", "report.json", |v| {
            v["pages"][0].as_object_mut().unwrap().remove(key);
        });
        assert!(
            Report::decode(&bytes).is_err(),
            "missing Instagram page key {key} decoded"
        );
    }

    let bytes = edited("instagram", "report.json", |v| {
        v["media_manifest"][0]
            .as_object_mut()
            .unwrap()
            .remove("creation_timestamp");
    });
    assert!(
        Report::decode(&bytes).is_err(),
        "missing Instagram media creation_timestamp decoded"
    );
}

#[test]
fn nullable_upstream_fields_continue_into_wordpress() {
    let bytes = edited("wordpress", "report.json", |v| {
        v["media_dir"] = serde_json::Value::Null
    });
    let Report::WordPress(w) = Report::decode(&bytes)
        .unwrap_or_else(|e| panic!("WordPress without --media did not decode: {e}"))
    else {
        panic!("wordpress family")
    };
    assert!(w.media_dir.is_none());

    let bytes = edited("wordpress", "media_manifest.json", |v| {
        v["entries"][0]["upload_key"] = serde_json::Value::Null
    });
    let Document::MediaManifest(m) = Document::decode("media_manifest.json", &bytes)
        .unwrap_or_else(|e| panic!("media reference outside uploads did not decode: {e}"))
    else {
        panic!("media manifest")
    };
    assert!(m.entries[0].upload_key.is_none());
}

#[test]
fn captured_documents_retain_all_fields_when_reserialized() {
    for mode in modes() {
        for (rel, bytes) in documents(&mode) {
            let original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let doc =
                Document::decode(&rel, &bytes).unwrap_or_else(|e| panic!("{mode}/{rel}: {e}"));
            assert_eq!(
                document_to_value(doc),
                original,
                "{mode}/{rel} lost or changed fields"
            );
        }
    }
}

#[test]
fn additive_fields_roundtrip_in_nested_rows_across_lab_documents() {
    type AdditiveCase = (&'static str, &'static str, fn(&mut serde_json::Value));
    let cases: [AdditiveCase; 9] = [
        ("hugo", "report.json", |v| {
            v["summary"]["by_class"]["future_count"] = 1.into();
        }),
        ("jekyll", "report.json", |v| {
            v["summary"]["future_summary"] = true.into();
            v["not_emitted"][0]["future_row"] = true.into();
            v["constructs"][0]["future_construct"] = true.into();
        }),
        ("substack", "report.json", |v| {
            v["source"]["future_source"] = true.into();
            v["dispositions"][0]["future_disposition"] = true.into();
            v["findings"][0]["future_finding"] = true.into();
        }),
        ("enex", "report.json", |v| {
            v["dispositions"][0]["future_disposition"] = true.into();
            v["findings"][0]["future_finding"] = true.into();
        }),
        ("hugo", "redirects.json", |v| {
            v["future_additive"] = true.into();
            v["redirects"][0]["future_row"] = true.into();
        }),
        ("wordpress", "media_manifest.json", |v| {
            v["future_additive"] = true.into();
            v["entries"][0]["future_row"] = true.into();
        }),
        ("obsidian", "attachments_manifest.json", |v| {
            v["future_additive"] = true.into();
            v["entries"][0]["future_row"] = true.into();
        }),
        ("link-audit", "link_audit.json", |v| {
            v["future_additive"] = true.into();
        }),
        ("frontmatter-review", "frontmatter_review.json", |v| {
            v["future_additive"] = true.into();
            v["field_summaries"][0]["future_summary"] = true.into();
            v["files"][0]["future_file"] = true.into();
            v["files"][0]["unknown_keys"][0]["future_key"] = true.into();
        }),
    ];
    for (mode, rel, edit) in cases {
        let bytes = edited(mode, rel, edit);
        let expected: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let doc = Document::decode(rel, &bytes).unwrap_or_else(|e| panic!("{mode}/{rel}: {e}"));
        assert_eq!(
            document_to_value(doc),
            expected,
            "{mode}/{rel} dropped an additive field"
        );
    }
}

#[test]
fn additive_fields_under_a_known_version_are_kept() {
    let bytes = edited("hugo", "report.json", |v| {
        v["later_field"] = serde_json::json!({"n": 1});
        v["pages"][0]["page_extra"] = true.into();
    });
    let Report::Hugo(h) = Report::decode(&bytes).unwrap() else {
        panic!()
    };
    assert_eq!(h.extra["later_field"]["n"], 1);
    assert_eq!(h.pages[0].extra["page_extra"], true);
}

#[test]
fn an_unlisted_class_is_disclosed_not_mapped() {
    let bytes = edited("jekyll", "report.json", |v| {
        v["pages"][0]["class"] = "partial".into()
    });
    let Report::Jekyll(j) = Report::decode(&bytes).unwrap() else {
        panic!()
    };
    assert_eq!(j.pages[0].class, Disposition::Unknown("partial".into()));
    assert_eq!(j.pages[0].class.as_str(), "partial");
    assert_eq!(
        serde_json::to_value(&j.pages[0].class).unwrap(),
        serde_json::json!("partial")
    );
}
