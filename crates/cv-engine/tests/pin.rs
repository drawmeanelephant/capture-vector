//! One pin: cv-engine's `BORIS_PIN` is exactly the engine the fixtures were
//! captured with (`fixtures/MANIFEST.toml` `engine_version`), which is
//! also what `xtask fetch-boris` builds and `xtask release` bundles.

use cv_contracts::build_info::BuildInfo;
use cv_core::engine::{BORIS_PIN, BORIS_RELEASE, BORIS_TAG};
use cv_engine::{content_audit, lab};
use cv_fixtures::manifest::Manifest;
use std::path::Path;

#[test]
fn pinned_engine_matches_fixture_manifest() {
    let m = Manifest::load(&cv_fixtures::fixtures_root().join("MANIFEST.toml"));
    let bi: BuildInfo = serde_json::from_str(&m.engine_version).unwrap();
    assert!(bi.is_boris());
    assert_eq!(bi.version, BORIS_PIN.version);
    assert_eq!(bi.vcs_revision, BORIS_PIN.vcs_revision);
}

/// The lab pin `scripts/fetch-migration-lab.sh` builds is the one the
/// adapter gates on.
#[test]
fn pinned_lab_matches_fixture_manifest() {
    let m = Manifest::load(&cv_fixtures::fixtures_root().join("MANIFEST.toml"));
    let pin = m.migration_lab.expect("[migration_lab] in MANIFEST.toml");
    assert_eq!(pin.tool_id, lab::PINNED.tool_id);
    assert_eq!(pin.commit, lab::PINNED.commit);
}

/// The content-audit pin `scripts/fetch-content-audit.sh` builds is the one
/// the dependent adapter lane will gate on.
#[test]
fn pinned_content_audit_matches_fixture_manifest() {
    let m = Manifest::load(&cv_fixtures::fixtures_root().join("MANIFEST.toml"));
    let pin = m.content_audit.expect("[content_audit] in MANIFEST.toml");
    let pinned = content_audit::PINNED;
    assert_eq!(pin.commit, pinned.commit);
    assert_eq!(pin.tool_id, pinned.tool_id);
    assert_eq!(pin.implementation_version, pinned.implementation_version);
    assert_eq!(pin.build_info_format, pinned.build_info_format);
    assert_eq!(
        pin.build_info_schema_version,
        pinned.build_info_schema_version
    );
    assert_eq!(pin.boris_grammar_pin, pinned.boris_grammar_pin);
}

#[test]
fn authority_oracle_matches_the_engine_pin() {
    let bytes =
        std::fs::read(cv_fixtures::fixtures_root().join("boris-authority-oracle.json")).unwrap();
    let oracle = cv_contracts::authority::decode_authority_oracle(&bytes).unwrap();
    assert_eq!(oracle.engine.version, cv_core::engine::BORIS_PIN.version);
    assert_eq!(
        oracle.engine.vcs_revision,
        cv_core::engine::BORIS_PIN.vcs_revision
    );
}

#[test]
fn engine_version_txt_matches_fixture_manifest() {
    let root = cv_fixtures::fixtures_root();
    let manifest = Manifest::load(&root.join("MANIFEST.toml"));
    let recorded = std::fs::read_to_string(root.join("engine-version.txt")).unwrap();
    assert_eq!(recorded.trim(), manifest.engine_version);
}

#[test]
fn rulepack_boris_citations_use_the_engine_tag_and_release() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tag_fragment = format!("/blob/{BORIS_TAG}/");
    let release_fragment = format!("Boris {BORIS_RELEASE} ");
    for rel in ["rulepacks/targets.toml", "rulepacks/SOURCES.md"] {
        let text = std::fs::read_to_string(repo.join(rel)).unwrap();
        for (line_no, line) in text.lines().enumerate() {
            let line_no = line_no + 1;
            if line.contains("github.com/drawmeanelephant/boris/blob/") {
                assert!(
                    line.contains(&tag_fragment),
                    "{rel}:{line_no} must cite {BORIS_TAG}: {line}"
                );
            }
            let boris_source =
                line.trim_start().starts_with("source = \"Boris ") || line.starts_with("## Boris ");
            if boris_source {
                assert!(
                    line.contains(&release_fragment),
                    "{rel}:{line_no} must name Boris {BORIS_RELEASE}: {line}"
                );
            }
        }
    }
}
