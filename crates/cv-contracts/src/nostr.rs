//! Boris Nostr NIP-23 artifact wire shapes, schema 1.
//!
//! These are decoding mirrors only. Boris owns event construction, signing,
//! relay transport, and classification; Capture Vector uses the typed shapes
//! to prove that exactly the sealed artifacts crossed each command boundary.

use serde::Deserialize;

pub const PLAN_FORMAT: &str = "boris-nostr-publication-plan";
pub const BUNDLE_FORMAT: &str = "boris-nostr-signed-bundle";
pub const REPORT_FORMAT: &str = "boris-nostr-publish-report";
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PublicationPlan {
    pub format: String,
    pub schema_version: u32,
    pub protocol: Protocol,
    pub site: serde_json::Value,
    pub author: Author,
    pub delivery: Delivery,
    pub articles: Vec<PlanArticle>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Protocol {
    pub nips_revision: String,
    pub research_date: String,
    pub kind: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Author {
    pub expected_pubkey: String,
    pub npub: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Delivery {
    pub relays: Vec<String>,
    pub timeout_ms: u64,
    pub retries: u64,
    pub config_digest: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PlanArticle {
    pub entity_id: String,
    pub source_path: String,
    pub canonical_url: String,
    pub kind: u32,
    pub published_at: String,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub content_digest: String,
    pub intention_digest: String,
    pub created_at: Option<u64>,
    pub created_at_policy: String,
    pub event_id: Option<String>,
    pub signature: Option<String>,
    pub naddr: String,
    pub naddr_uri: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ArtifactRef {
    pub format: String,
    pub schema_version: u32,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SignedBundle {
    pub format: String,
    pub schema_version: u32,
    pub protocol: Protocol,
    pub plan: ArtifactRef,
    pub signer: Signer,
    pub articles: Vec<SignedArticle>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Signer {
    pub pubkey: String,
    pub created_at_policy: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SignedArticle {
    pub entity_id: String,
    pub d: String,
    pub intention_digest: String,
    pub disposition: String,
    pub created_at: u64,
    pub published_at_unix: u64,
    pub event_id: String,
    pub signature: String,
    pub signature_verified: bool,
    pub event: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Classification {
    Complete,
    Partial,
    Failed,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PublishReport {
    pub format: String,
    pub schema_version: u32,
    pub plan: ArtifactRef,
    pub bundle: ArtifactRef,
    pub signer: ReportSigner,
    pub classification: Classification,
    pub relays: Vec<RelayReport>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ReportSigner {
    pub pubkey: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RelayReport {
    pub url: String,
    pub outcome: String,
    pub attempts: u64,
    pub events: Vec<RelayEventReport>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RelayEventReport {
    pub entity_id: String,
    pub event_id: String,
    pub result: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NostrDecodeError {
    UnsupportedFormat(String),
    UnsupportedSchemaVersion(u32),
    Json(String),
}

impl core::fmt::Display for NostrDecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedFormat(format) => {
                write!(f, "unsupported Nostr artifact format `{format}`")
            }
            Self::UnsupportedSchemaVersion(v) => {
                write!(f, "unsupported Nostr artifact schema_version {v}")
            }
            Self::Json(e) => write!(f, "malformed Nostr artifact: {e}"),
        }
    }
}

impl std::error::Error for NostrDecodeError {}

fn decode_value(bytes: &[u8], format: &str) -> Result<serde_json::Value, NostrDecodeError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| NostrDecodeError::Json(e.to_string()))?;
    let found = value
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if found != format {
        return Err(NostrDecodeError::UnsupportedFormat(found.into()));
    }
    let version = value
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if version != u64::from(SCHEMA_VERSION) {
        return Err(NostrDecodeError::UnsupportedSchemaVersion(version as u32));
    }
    Ok(value)
}

pub fn decode_publication_plan(bytes: &[u8]) -> Result<PublicationPlan, NostrDecodeError> {
    serde_json::from_value(decode_value(bytes, PLAN_FORMAT)?)
        .map_err(|e| NostrDecodeError::Json(e.to_string()))
}

pub fn decode_signed_bundle(bytes: &[u8]) -> Result<SignedBundle, NostrDecodeError> {
    serde_json::from_value(decode_value(bytes, BUNDLE_FORMAT)?)
        .map_err(|e| NostrDecodeError::Json(e.to_string()))
}

pub fn decode_publish_report(bytes: &[u8]) -> Result<PublishReport, NostrDecodeError> {
    serde_json::from_value(decode_value(bytes, REPORT_FORMAT)?)
        .map_err(|e| NostrDecodeError::Json(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
