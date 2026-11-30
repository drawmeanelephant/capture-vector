use serde::{Deserialize, Deserializer, Serialize};

use super::super::{Disposition, Extra};

/// Instagram `report.json` is schema 3 at the pinned lab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstagramReport {
    pub format: String,
    pub schema_version: u32,
    pub tool_version: String,
    pub source_dump: String,
    pub summary: InstagramSummary,
    pub pages: Vec<InstagramPage>,
    pub media_manifest: Vec<InstagramReportMedia>,
    pub missing_media: Vec<InstagramMissingMedia>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstagramSummary {
    pub pages: u64,
    pub posts: u64,
    pub reels: u64,
    pub stories: u64,
    pub other: u64,
    pub media_manifest: u64,
    pub missing_media: u64,
    pub human_review: u64,
    pub unsupported: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

fn required_nullable<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstagramPage {
    pub output_path: String,
    pub entity_id: String,
    pub human_entity_id: String,
    pub human_slug: String,
    pub kind: String,
    pub title: String,
    #[serde(deserialize_with = "required_nullable")]
    pub timestamp: Option<i64>,
    #[serde(deserialize_with = "required_nullable")]
    pub iso_timestamp: Option<String>,
    pub conversion: Disposition,
    pub source_json_path: String,
    pub media_count: u64,
    pub id_strategy: String,
    pub cover_asset: Option<String>,
    pub hashtags: Vec<String>,
    pub notes: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstagramReportMedia {
    pub entity_id: String,
    pub source_uri: String,
    pub content_asset: Option<String>,
    pub reference: Option<String>,
    pub trunk_asset: Option<String>,
    pub trunk_reference: Option<String>,
    pub status: String,
    pub kind: String,
    #[serde(deserialize_with = "required_nullable")]
    pub creation_timestamp: Option<i64>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstagramMissingMedia {
    pub entity_id: String,
    pub source_uri: String,
    pub status: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Instagram `media_manifest.json` (`boris-instagram-media-manifest`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstagramMediaManifest {
    pub format: String,
    pub schema_version: u32,
    pub policy: String,
    pub note: String,
    pub entries: Vec<InstagramMediaEntry>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstagramMediaEntry {
    pub entity_id: String,
    pub source_uri: String,
    pub content_asset: Option<String>,
    pub reference: Option<String>,
    pub trunk_asset: Option<String>,
    pub trunk_reference: Option<String>,
    pub status: String,
    pub kind: String,
    #[serde(flatten)]
    pub extra: Extra,
}
