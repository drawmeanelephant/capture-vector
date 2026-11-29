use serde::{Deserialize, Serialize};

use super::super::{Disposition, Extra};
use super::PageLocalCopy;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionReport {
    pub format: String,
    pub schema_version: u32,
    pub tool_version: String,
    pub source_export: String,
    pub summary: NotionSummary,
    pub pages: Vec<NotionPage>,
    pub links: Vec<NotionLink>,
    pub hazards: Vec<NotionHazard>,
    pub media: Vec<NotionMediaEntry>,
    pub unsupported_items: Vec<NotionUnsupportedItem>,
    pub human_review: Vec<NotionHumanReview>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionSummary {
    pub pages: u64,
    pub media: u64,
    pub links_resolved: u64,
    pub links_unresolved: u64,
    pub links_ambiguous: u64,
    pub databases: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionPage {
    pub source_path: String,
    pub entity_id: String,
    pub output_path: String,
    pub title: String,
    pub conversion: Disposition,
    pub notes: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionLink {
    pub source_path: String,
    pub raw: String,
    pub status: String,
    pub resolved_to: Option<String>,
    pub note: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionHazard {
    pub kind: String,
    pub source_path: String,
    pub detail: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionMediaEntry {
    pub source_path: String,
    pub referenced: bool,
    pub copied: bool,
    pub copies: Vec<PageLocalCopy>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionUnsupportedItem {
    pub source_path: String,
    pub kind: String,
    pub detail: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionHumanReview {
    pub source_path: String,
    pub reason: String,
    pub detail: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Notion `media_manifest.json` (`boris-notion-media-manifest`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotionMediaManifest {
    pub format: String,
    pub schema_version: u32,
    pub policy: String,
    pub entries: Vec<NotionMediaEntry>,
    #[serde(flatten)]
    pub extra: Extra,
}
