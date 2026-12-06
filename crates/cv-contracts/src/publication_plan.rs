//! Boris normalized publication-plan wire shape, schema 1.
//!
//! This is a decoding mirror only. Boris owns normalization and publication
//! semantics; Capture Vector uses the typed declaration to carry the selected
//! explicit HTML compilation inputs without inventing defaults of its own.

use serde::Deserialize;

pub const PLAN_FORMAT: &str = "boris-publication-plan";
pub const PLAN_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationPlan {
    pub format: String,
    pub schema_version: u32,
    pub input: String,
    pub input_format: PlanInputFormat,
    pub site: Option<PlanSite>,
    #[serde(default)]
    pub publication: Option<PlanPublication>,
    pub targets: Vec<PlanTarget>,
    pub editions: PlanEditions,
    #[serde(default)]
    pub nostr: Option<PlanNostr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanInputFormat {
    Markdown,
    Textile,
    Cook,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanSite {
    pub url: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "target", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PlanPublication {
    GithubPages {
        base_url: String,
        origin: String,
        base_path: String,
        site_kind: PagesSiteKind,
    },
    StandardSite {
        base_url: String,
        origin: String,
        base_path: String,
        did: String,
        #[serde(default)]
        pds_origin: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        show_in_discover: Option<bool>,
        #[serde(default)]
        include: Vec<String>,
        #[serde(default)]
        exclude: Vec<String>,
        #[serde(default)]
        prune: Option<bool>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PagesSiteKind {
    ProjectSite,
    RootSite,
    CustomDomain,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanTarget {
    pub name: String,
    pub output: String,
    #[serde(rename = "public")]
    pub public: bool,
    pub theme: Option<String>,
    pub layout: Option<String>,
    pub layout_rules: Vec<PlanLayoutRule>,
    pub projections: PlanProjections,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanLayoutRule {
    pub selector: String,
    pub layout: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanProjections {
    pub html: bool,
    pub sitemap: Option<PlanPath>,
    pub rss: Option<PlanRss>,
    pub llms: Option<PlanPath>,
    #[serde(rename = "static")]
    pub static_files: Option<PlanStaticDir>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanPath {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRss {
    pub path: String,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanStaticDir {
    pub dir: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanEditions {
    pub ir: Option<PlanEdition>,
    pub rag: Option<PlanRagEdition>,
    pub context: Option<PlanContextEdition>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanEdition {
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRagEdition {
    pub output: String,
    pub scope: Option<String>,
    pub split_size: Option<u64>,
    pub bundles_only: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanContextEdition {
    pub output: String,
    pub scope: Option<String>,
    pub split_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanNostr {
    pub enabled: bool,
    pub kind: u32,
    pub pubkey: String,
    pub articles: Vec<String>,
    pub relays: Vec<String>,
    pub timeout_ms: u64,
    pub retries: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanDecodeError {
    UnsupportedFormat(String),
    UnsupportedSchemaVersion(u32),
    Json(String),
}

impl core::fmt::Display for PlanDecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedFormat(format) => {
                write!(f, "unsupported publication plan format `{format}`")
            }
            Self::UnsupportedSchemaVersion(v) => {
                write!(f, "unsupported publication-plan schema_version {v}")
            }
            Self::Json(e) => write!(f, "malformed publication plan: {e}"),
        }
    }
}

impl std::error::Error for PlanDecodeError {}

/// Decode a schema-1 normalized Boris publication plan. Later schema
/// versions fail closed because authentication/head policy must never be
/// silently dropped by an older consumer.
pub fn decode_publication_plan(bytes: &[u8]) -> Result<PublicationPlan, PlanDecodeError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| PlanDecodeError::Json(e.to_string()))?;
    let format = value
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if format != PLAN_FORMAT {
        return Err(PlanDecodeError::UnsupportedFormat(format.into()));
    }
    let version = value
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if version != u64::from(PLAN_SCHEMA_VERSION) {
        return Err(PlanDecodeError::UnsupportedSchemaVersion(version as u32));
    }
    serde_json::from_value(value).map_err(|e| PlanDecodeError::Json(e.to_string()))
}
