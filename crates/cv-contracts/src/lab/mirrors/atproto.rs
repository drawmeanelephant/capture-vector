use serde::{Deserialize, Serialize};

use super::super::Extra;

/// AT Protocol input identity. The pinned ATProto report and inventory are
/// keyed by `tool`, not `format`, and carry no `schema_version` or
/// `tool_version`; those fields are deliberately absent here too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoInput {
    pub root: String,
    pub repo_car: String,
    pub sha256: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoInventory {
    pub tool: String,
    pub input: AtprotoInput,
    pub repo: AtprotoRepoInventory,
    pub collections: Vec<AtprotoCollectionCount>,
    pub posts: AtprotoPostInventory,
    pub embeds: Vec<AtprotoEmbedCount>,
    pub blobs_dir_present: bool,
    pub blobs: Vec<AtprotoBlob>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoRepoInventory {
    pub did: String,
    pub rev: String,
    pub records: u64,
    pub blocks: u64,
    pub unparseable: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoCollectionCount {
    pub nsid: String,
    pub count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoPostInventory {
    pub count: u64,
    pub top_level: u64,
    pub self_replies: u64,
    pub external_replies: u64,
    pub threads: Vec<AtprotoThreadCount>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoThreadCount {
    pub root_rkey: String,
    pub replies: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoEmbedCount {
    #[serde(rename = "type")]
    pub kind: String,
    pub count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoBlob {
    pub cid: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub cid_valid: bool,
    pub present: bool,
    pub used_by: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoReport {
    pub tool: String,
    pub mode: String,
    pub input: AtprotoInput,
    pub did: String,
    pub records: u64,
    pub emitted: u64,
    pub threads: u64,
    pub replies: u64,
    pub blobs_missing: u64,
    pub profile_records: u64,
    pub collections: Vec<AtprotoReportCollection>,
    /// Empty in the pinned capture, so no row fields are invented here.
    pub review: Vec<serde_json::Value>,
    pub assets: Vec<AtprotoReportAsset>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoReportCollection {
    pub nsid: String,
    pub count: u64,
    pub emitted: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoReportAsset {
    pub source_path: String,
    pub source: String,
    pub dest: String,
    pub kind: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `provenance.json` for ATProto. It has a `format` string but no
/// `schema_version`; the mirror keeps that distinction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoProvenance {
    pub format: String,
    pub repo_car_sha256: String,
    pub did: String,
    pub rev: String,
    pub pages: Vec<AtprotoProvenancePage>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoProvenancePage {
    pub id: String,
    pub at_uri: String,
    pub collection: String,
    pub rkey: String,
    pub reply_parent_uri: Option<String>,
    pub reply_root_uri: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}
