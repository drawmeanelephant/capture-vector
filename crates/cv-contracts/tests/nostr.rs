use cv_contracts::nostr::{
    Classification, decode_publication_plan, decode_publish_report, decode_signed_bundle,
};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/captures/nostr")
            .join(name),
    )
    .unwrap()
}

#[test]
fn pinned_boris_artifacts_decode_and_bind_the_chain() {
    let plan_bytes = fixture("plan.json");
    let bundle_bytes = fixture("signed-bundle.json");
    let report_bytes = fixture("publish-report.json");
    let plan = decode_publication_plan(&plan_bytes).unwrap();
    let bundle = decode_signed_bundle(&bundle_bytes).unwrap();
    let report = decode_publish_report(&report_bytes).unwrap();
    assert_eq!(plan.articles.len(), 2);
    assert_eq!(
        bundle.plan.digest,
        format!("{:x}", Sha256::digest(&plan_bytes))
    );
    assert_eq!(report.plan.digest, bundle.plan.digest);
    assert_eq!(
        report.bundle.digest,
        format!("{:x}", Sha256::digest(&bundle_bytes))
    );
    assert_eq!(report.classification, Classification::Failed);
}
