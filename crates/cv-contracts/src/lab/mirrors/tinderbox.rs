use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::super::{Disposition, Extra};

/// Tinderbox source identity. `uuid` and `saved_by` appear in the pinned
/// inventory but not in the emit report; absence stays absence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxSource {
    pub path: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_by: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxInventory {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub tool_version: String,
    pub source: TinderboxSource,
    pub counts: TinderboxInventoryCounts,
    pub user_attributes: Vec<String>,
    pub link_type_histogram: Vec<TinderboxLinkTypeCount>,
    pub notes: Vec<TinderboxInventoryNote>,
    pub links: Vec<TinderboxInventoryLink>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxInventoryCounts {
    pub notes: u64,
    pub aliases: u64,
    pub prototypes: u64,
    pub agents: u64,
    pub adornments: u64,
    pub links: u64,
    pub text_links: u64,
    pub user_attributes: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxLinkTypeCount {
    pub name: String,
    pub count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxInventoryNote {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub parent_id: Option<String>,
    pub sibling_index: u64,
    pub depth: u64,
    pub text_length: u64,
    pub text_empty: bool,
    pub has_html: bool,
    pub has_rtfd: bool,
    pub is_alias: bool,
    pub alias_of: Option<String>,
    pub is_prototype: bool,
    pub prototype: Option<String>,
    pub system_attributes: BTreeMap<String, String>,
    pub user_attributes: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxInventoryLink {
    #[serde(rename = "type")]
    pub kind: String,
    pub source_id: String,
    pub dest_id: String,
    pub sstart: i64,
    pub slen: i64,
    pub dstart: Option<i64>,
    pub dlen: Option<i64>,
    pub is_text_link: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxReport {
    pub format: String,
    pub schema_version: u32,
    pub mode: String,
    pub tool_version: String,
    pub source: TinderboxSource,
    pub counts: TinderboxReportCounts,
    pub pages: Vec<TinderboxPage>,
    pub skipped: Vec<String>,
    pub links: Vec<TinderboxReportLink>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxReportCounts {
    pub notes_inventoried: u64,
    pub pages_emitted: u64,
    pub skipped: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxPage {
    pub source_id: String,
    pub entity_id: String,
    pub class: Disposition,
    pub dropped_user_attrs: Vec<String>,
    pub wiki_targets: Vec<String>,
    /// Empty in the pinned capture, so no relation row fields are invented.
    pub relations: Vec<serde_json::Value>,
    pub review: Vec<String>,
    pub gate_ok: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinderboxReportLink {
    #[serde(rename = "type")]
    pub kind: String,
    pub source_id: String,
    pub dest_id: String,
    pub is_text_link: bool,
    pub landing: String,
    #[serde(flatten)]
    pub extra: Extra,
}
