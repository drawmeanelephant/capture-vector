use serde::{Deserialize, Serialize};

use super::super::Extra;

/// Astro `report.json`: read-only archaeology, not an emit report. It has
/// no Boris page rows and no conversion-class table; `human_review` is its
/// review evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroReport {
    pub format: String,
    pub schema_version: u32,
    pub tool_version: String,
    pub scan_root: String,
    pub summary: AstroSummary,
    pub proposed_entity_kind_counts: AstroProposedEntityKindCounts,
    pub proposed_entity_accounting_valid: bool,
    pub inventory: Vec<AstroInventoryEntry>,
    pub stitches: Vec<AstroStitch>,
    pub proposed_ids: Vec<AstroProposedId>,
    pub parent_child_candidates: Vec<AstroParentChildCandidate>,
    pub links: Vec<AstroLink>,
    pub broken_links: Vec<AstroBrokenLink>,
    pub slug_conflicts: Vec<AstroSlugConflict>,
    pub assets: Vec<AstroAsset>,
    pub missing_assets: Vec<AstroMissingAsset>,
    pub mdx_components: Vec<AstroMdxComponent>,
    pub hazards: Vec<AstroHazard>,
    pub human_review: Vec<AstroHumanReview>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroSummary {
    pub inventory_count: u64,
    pub content_page_count: u64,
    pub stitch_count: u64,
    pub complete_stitch_count: u64,
    pub proposed_id_count: u64,
    pub parent_child_count: u64,
    pub link_count: u64,
    pub broken_link_count: u64,
    pub slug_conflict_count: u64,
    pub asset_count: u64,
    pub missing_asset_count: u64,
    pub hazard_count: u64,
    pub human_review_count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroProposedEntityKindCounts {
    pub source_record: u64,
    pub generated_trunk: u64,
    pub generated_index: u64,
    pub custom_route: u64,
    pub alias: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroInventoryEntry {
    pub source_path: String,
    pub kind: String,
    pub bytes: u64,
    pub extension: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroStitch {
    pub logical_slug: String,
    pub content_path: Option<String>,
    pub route_path: String,
    pub layout_path: String,
    pub complete: bool,
    pub notes: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroProposedId {
    pub source_path: String,
    pub proposed_entity_id: String,
    pub basis: String,
    pub kind: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroParentChildCandidate {
    pub child_source_path: String,
    pub child_entity_id: String,
    pub candidate_parent_id: String,
    pub reason: String,
    pub confidence: String,
    pub decision: String,
    pub resolved_target: String,
    pub target_kind: String,
    #[serde(rename = "EPARENTNOTTRUNK_risk")]
    pub eparentnottrunk_risk: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroLink {
    pub source_path: String,
    pub kind: String,
    pub target: String,
    pub line: u64,
    pub internal: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroBrokenLink {
    pub source_path: String,
    pub target: String,
    pub line: u64,
    pub reason: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroSlugConflict {
    pub slug: String,
    pub kind: String,
    pub source_paths: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroAsset {
    pub source_path: String,
    pub kind: String,
    pub bytes: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroMissingAsset {
    pub source_path: String,
    pub referenced: String,
    pub line: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroMdxComponent {
    pub source_path: String,
    pub tag: String,
    pub classification: String,
    pub deterministic_transform: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroHazard {
    pub source_path: String,
    pub code: String,
    pub severity: String,
    pub message: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AstroHumanReview {
    pub source_path: String,
    pub reason: String,
    pub codes: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}
