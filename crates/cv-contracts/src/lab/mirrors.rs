//! Typed rows for the migration-lab families whose mirrors do not fit in `lab.rs`.

use serde::{Deserialize, Serialize};

use super::{Disposition, DispositionCount, Extra, FieldDisposition, Finding, SourceRoot};

mod astro;
mod atproto;
mod instagram;
mod notion;
mod tinderbox;
pub use astro::*;
pub use atproto::*;
pub use instagram::*;
pub use notion::*;
pub use tinderbox::*;

/// Ghost `source`: the export path/hash/version. `exported_on` appears in
/// inventory but not in the emit report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GhostSource {
    pub path: String,
    pub sha256: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported_on: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GhostReport {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub tool_version: String,
    pub source: GhostSource,
    pub dispositions: Vec<DispositionCount>,
    pub pages: Vec<GhostPage>,
    pub findings: Vec<Finding>,
    pub assets: Vec<GhostAsset>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GhostPage {
    pub entity_id: String,
    pub output: String,
    pub ghost_status: String,
    pub boris_status: String,
    pub visibility: String,
    pub body_format: String,
    pub conversion: Disposition,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GhostAsset {
    pub entity_id: String,
    pub source: String,
    pub output: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsReport {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub tool_version: String,
    pub source: SourceRoot,
    pub counts: MkDocsReportCounts,
    pub dispositions: Vec<DispositionCount>,
    pub pages: Vec<MkDocsPage>,
    pub includes: Vec<MkDocsInclude>,
    pub assets: Vec<MkDocsAsset>,
    pub events: Vec<MkDocsEvent>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsReportCounts {
    pub pages: u64,
    pub trunks: u64,
    pub satellites: u64,
    pub generated_trunks: u64,
    pub unlisted_trunks: u64,
    pub pages_needing_review: u64,
    pub includes: u64,
    pub assets: u64,
    pub events: u64,
    pub human_review_events: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsPage {
    pub id: String,
    pub output: String,
    pub source: Option<String>,
    pub role: String,
    pub parent: Option<String>,
    pub title: String,
    pub title_source: String,
    pub nav_depth: u64,
    pub nav_trail: String,
    pub class: Disposition,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsInclude {
    pub source: String,
    pub output: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsAsset {
    pub page: String,
    pub source: String,
    pub output: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsEvent {
    pub page: String,
    pub line: u64,
    pub construct: String,
    pub class: Disposition,
    pub detail: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Mastodon's emit report. Unlike the other emit families, schema 1 carries
/// no `tool_version`; the mirror preserves that absence rather than inventing
/// a version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonReport {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub pages_emitted: u64,
    pub not_emitted: MastodonNotEmitted,
    pub pages: Vec<MastodonPage>,
    pub review: Vec<MastodonReview>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonNotEmitted {
    pub followers_only: u64,
    pub direct: u64,
    pub announce: u64,
    pub likes: u64,
    pub bookmarks: u64,
    pub unknown: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonPage {
    pub id: String,
    pub path: String,
    pub parent: Option<String>,
    pub status: String,
    pub visibility: String,
    pub class: Disposition,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonReview {
    pub page: String,
    pub class: Disposition,
    pub reason: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GhostInventory {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub tool_version: String,
    pub source: GhostSource,
    pub dispositions: Vec<DispositionCount>,
    pub posts: Vec<GhostInventoryPost>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GhostInventoryPost {
    pub slug: String,
    pub id: String,
    pub uuid: String,
    pub title: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub status: String,
    pub visibility: String,
    pub body_format: String,
    pub published_at: String,
    pub feature_image: Option<String>,
    pub tags: Vec<String>,
    pub internal_tags: Vec<String>,
    pub authors: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// MkDocs' inventory keeps its detailed nav/link/admonition/tab/snippet
/// evidence in `extra`; the typed surface is the count summary, the construct
/// dispositions, and the page list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsInventory {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub tool_version: String,
    pub source: SourceRoot,
    pub counts: MkDocsInventoryCounts,
    pub dispositions: Vec<DispositionCount>,
    pub pages: Vec<MkDocsInventoryPage>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsInventoryCounts {
    pub pages: u64,
    pub pages_in_nav: u64,
    pub pages_not_in_nav: u64,
    pub nav_entries: u64,
    pub links: u64,
    pub missing_link_targets: u64,
    pub bad_heading_fragments: u64,
    pub admonitions: u64,
    pub tabs: u64,
    pub snippets: u64,
    pub missing_snippet_targets: u64,
    pub python_tags: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsInventoryPage {
    pub path: String,
    pub in_nav: bool,
    pub title: Option<String>,
    pub frontmatter_keys: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonInventory {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub tool_version: String,
    pub actor: MastodonActorInventory,
    pub activities: MastodonActivityCounts,
    pub dispositions: Vec<DispositionCount>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonActorInventory {
    pub id: String,
    pub actor_json_present: bool,
    pub has_public_key: bool,
    pub keys: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonActivityCounts {
    pub create: u64,
    pub announce: u64,
    pub unknown: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Mastodon `provenance_manifest.json`: one entry per emitted status page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonProvenanceManifest {
    pub format: String,
    pub schema_version: u32,
    pub pages: Vec<MastodonProvenancePage>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonProvenancePage {
    pub id: String,
    pub status_uri: String,
    pub activity_id: String,
    pub object_type: String,
    pub visibility: String,
    pub published: String,
    pub updated: Option<String>,
    pub in_reply_to: Option<String>,
    pub in_reply_to_redacted: bool,
    pub thread_role: String,
    pub thread_root: Option<String>,
    pub thread_depth: u64,
    pub sensitive: bool,
    pub content_warning: bool,
    pub summary_source: String,
    pub mentions: Vec<String>,
    pub emoji: Vec<String>,
    pub assets: Vec<MastodonProvenanceAsset>,
    pub conversion: Disposition,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MastodonProvenanceAsset {
    pub kind: String,
    pub source: String,
    pub dest: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// MkDocs `provenance_manifest.json` (`boris-mkdocs-provenance`): one record
/// per emitted page, with dropped front matter preserved as evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsProvenanceManifest {
    pub format: String,
    pub schema_version: u32,
    pub records: Vec<MkDocsProvenanceRecord>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsProvenanceRecord {
    pub id: String,
    pub source: Option<String>,
    pub nav_title: Option<String>,
    pub dropped_front_matter: Vec<MkDocsDroppedFrontMatter>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MkDocsDroppedFrontMatter {
    pub key: String,
    pub value: String,
    #[serde(flatten)]
    pub extra: Extra,
}

// ---- mode-specific manifests ---------------------------------------------

/// Hugo `redirects.json`: aliases and old routes, mapped to entity ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Redirects {
    pub format: String,
    pub schema_version: u32,
    pub redirects: Vec<Redirect>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Redirect {
    pub kind: String,
    pub from: String,
    pub to_entity_id: String,
    pub source: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// WordPress `media_manifest.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaManifest {
    pub format: String,
    pub schema_version: u32,
    pub policy: String,
    pub entries: Vec<MediaEntry>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaEntry {
    pub source_output: String,
    pub original_reference: String,
    pub upload_key: Option<String>,
    pub matched_source: Option<String>,
    pub emitted_asset_path: Option<String>,
    pub status: String,
    pub reason: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One page-local copy of a referenced media source. `output_path` is the
/// out-relative content path; `reference` is the page-sibling spelling emitted
/// in Markdown or HTML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageLocalCopy {
    pub page_output_path: String,
    pub output_path: String,
    pub reference: String,
    pub copied: bool,
    pub status: String,
    pub reason: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Obsidian `attachments_manifest.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttachmentsManifest {
    pub format: String,
    pub schema_version: u32,
    pub policy: String,
    pub entries: Vec<Attachment>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub source_path: String,
    pub referenced: bool,
    pub copied: bool,
    pub copies: Vec<PageLocalCopy>,
    #[serde(flatten)]
    pub extra: Extra,
}

// ---- cross-cutting modes -------------------------------------------------

/// `link-audit` `link_audit.json`. Findings are the lab's advisory
/// evidence only; Capture Vector never promotes them to Boris authority.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkAudit {
    pub format: String,
    pub schema_version: u32,
    pub html_files: u64,
    pub findings: Vec<LinkAuditFinding>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkAuditFinding {
    pub source: String,
    pub target: String,
    pub line: u64,
    pub kind: String,
    pub reason: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `frontmatter-review` `frontmatter_review.json` (schema 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrontmatterReview {
    pub format: String,
    pub schema_version: u32,
    pub tool_version: String,
    pub source_root: String,
    pub total_unknown_keys: u64,
    pub total_occurrences: u64,
    pub field_summaries: Vec<FieldSummary>,
    pub files: Vec<ReviewedFile>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSummary {
    pub key: String,
    pub disposition: FieldDisposition,
    pub occurrence_count: u64,
    pub affected_file_count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewedFile {
    pub source_path: String,
    pub incompatible_fence: bool,
    pub unknown_keys: Vec<UnknownKey>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnknownKey {
    pub key: String,
    pub line: u64,
    pub value: String,
    pub disposition: FieldDisposition,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `asset_filename_manifest.json`: one row per discovered asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetFilenameManifest {
    pub format: String,
    pub schema_version: u32,
    pub policy: String,
    pub assets: Vec<AssetFilenameAsset>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetFilenameAsset {
    pub source_path: String,
    pub within_tree_source: String,
    pub page_stem: String,
    pub within_tree_dest: String,
    pub dest_path: String,
    pub action: String,
    pub reason: String,
    pub sha256: Option<String>,
    pub bytes: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `rewrite_manifest.json`: Markdown destination rewrites in the candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetFilenameRewriteManifest {
    pub format: String,
    pub schema_version: u32,
    pub rewrites: Vec<AssetFilenameRewrite>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetFilenameRewrite {
    pub page_path: String,
    pub original_dest: String,
    pub rewritten_dest: String,
    pub reason: String,
    #[serde(flatten)]
    pub extra: Extra,
}
