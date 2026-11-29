use cv_contracts::lab::{Document, Report};
use cv_engine::adopt;
use cv_store::imports::{self as store};
use std::collections::BTreeMap;
use std::path::Path;

use super::harness::{tree_state, walk_files, workspace_with_capture, write};

fn run_out(root: &Path, run_id: &str) -> std::path::PathBuf {
    store::run_dir(root, run_id).unwrap().join(store::OUT)
}

fn run_report(root: &Path, run_id: &str) -> Report {
    let bytes = std::fs::read(run_out(root, run_id).join("report.json")).unwrap();
    Report::decode(&bytes).expect("pinned report decodes")
}

fn report_json(root: &Path, run_id: &str) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(run_out(root, run_id).join("report.json")).unwrap())
        .unwrap()
}

fn assert_unregistered_capture_refuses_before_target_writes(root: &Path, run_id: &str) {
    let target_tmp = tempfile::tempdir().unwrap();
    let target = target_tmp.path().canonicalize().unwrap();
    write(
        &target.join("content/index.md"),
        b"---\ntitle: Target\n---\nTarget\n",
    );
    drop(cv_store::workspace_mutation::lock_for_content_mutation(&target).unwrap());
    let before = tree_state(&target);

    let err = adopt::source(root, run_id)
        .and_then(|src| {
            adopt::transact(
                &target,
                &src,
                "content",
                Some("imported"),
                "existing",
                &BTreeMap::new(),
                7,
            )
        })
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("is not an exact registered emitting mode"),
        "the capture remains unregistered evidence rather than an adoption candidate: {err}"
    );
    assert_eq!(
        tree_state(&target),
        before,
        "the refused adoption writes nothing to the target workspace"
    );
    assert!(
        !target.join(store::DIR).exists(),
        "the refused source writes no target import sidecars"
    );
}

pub(crate) fn prove_astro_scan_capture_is_not_adoptable(run_id: &str) {
    let (_ws_tmp, workspace, record) = workspace_with_capture("astro", "--root", run_id);
    let out = run_out(&workspace, &record.run_id);
    assert!(
        !out.join("content").exists(),
        "the pinned astro capture emits scan archaeology only, with no candidate content tree"
    );
    assert_eq!(
        walk_files(&out).len(),
        3,
        "the pinned astro output is only the ownership marker, report.json, and REPORT.md"
    );
    let decoded = run_report(&workspace, &record.run_id);
    assert!(decoded.pages().is_empty());
    let Report::Astro(report) = decoded else {
        panic!("astro family")
    };
    assert_eq!(report.summary.content_page_count, 7);
    assert!(
        report_json(&workspace, &record.run_id)
            .get("pages")
            .is_none(),
        "astro has proposed scan ids, not emitted page rows"
    );
    assert_unregistered_capture_refuses_before_target_writes(&workspace, &record.run_id);
}

pub(crate) fn prove_atproto_capture_lacks_page_output_authority(run_id: &str) {
    let (_ws_tmp, workspace, record) = workspace_with_capture("atproto", "--root", run_id);
    let out = run_out(&workspace, &record.run_id);
    assert_eq!(
        walk_files(&out.join("content")).len(),
        5,
        "the pinned atproto capture does emit four Markdown pages plus one in-content blob asset"
    );
    let decoded = run_report(&workspace, &record.run_id);
    assert!(
        decoded.pages().is_empty(),
        "the mirrored atproto report therefore exposes no adoption page-output authority"
    );
    let Report::Atproto(report) = &decoded else {
        panic!("atproto family")
    };
    assert_eq!(report.emitted, 4);
    assert!(
        report_json(&workspace, &record.run_id)
            .get("pages")
            .is_none(),
        "the tool-keyed atproto report carries collection totals but no page rows"
    );

    let provenance_bytes = std::fs::read(out.join("provenance.json")).unwrap();
    let Document::AtprotoProvenance(provenance) =
        Document::decode("provenance.json", &provenance_bytes).expect("atproto provenance decodes")
    else {
        panic!("atproto provenance family")
    };
    assert_eq!(provenance.pages.len(), 4);
    let provenance_json: serde_json::Value = serde_json::from_slice(&provenance_bytes).unwrap();
    assert!(
        provenance_json["pages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|page| {
                page.get("output").is_none()
                    && page.get("output_path").is_none()
                    && page.get("path").is_none()
            }),
        "atproto provenance names AT URIs and rkeys, not output paths"
    );
    assert_unregistered_capture_refuses_before_target_writes(&workspace, &record.run_id);
}

pub(crate) fn prove_tinderbox_capture_lacks_page_output_authority(run_id: &str) {
    let (_ws_tmp, workspace, record) = workspace_with_capture("tinderbox", "--tbx", run_id);
    let out = run_out(&workspace, &record.run_id);
    assert_eq!(
        walk_files(&out.join("content")).len(),
        37,
        "the pinned tinderbox capture emits thirty-seven Markdown files"
    );
    assert!(
        record.inputs[0].path.ends_with("source.tbx"),
        "the tinderbox run exercises the mode's file-valued --tbx input shape"
    );
    let decoded = run_report(&workspace, &record.run_id);
    let rows = decoded.pages();
    assert_eq!(rows.len(), 37);
    let Report::Tinderbox(report) = &decoded else {
        panic!("tinderbox family")
    };
    assert_eq!(report.counts.pages_emitted, 37);
    assert!(
        rows.iter().all(|row| row.output.is_none()),
        "tinderbox report rows name entity ids but deliberately carry no output-path authority"
    );
    assert!(
        report_json(&workspace, &record.run_id)["pages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|page| page.get("output").is_none() && page.get("output_path").is_none()),
        "the pinned report bytes do not contain output fields to infer"
    );
    assert_unregistered_capture_refuses_before_target_writes(&workspace, &record.run_id);
}
