//! Boris publication-profile wire shape, schema 1.
//!
//! This is a decoding mirror only. Capture Vector uses the typed structure
//! to enumerate paths it must protect before spawning Boris; target rules,
//! publication semantics, and validation remain Boris-owned.

use serde::Deserialize;

pub const PROFILE_FORMAT: &str = "boris-publication-profile";
pub const PROFILE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PublicationProfile {
    pub format: String,
    pub schema_version: u32,
    #[serde(default)]
    pub input: Option<String>,
    #[serde(default)]
    pub input_format: Option<InputFormat>,
    #[serde(default)]
    pub site: ProfileSite,
    #[serde(default)]
    pub publication: Option<Publication>,
    #[serde(default)]
    pub targets: Vec<HtmlTarget>,
    #[serde(default)]
    pub editions: ProfileEditions,
    #[serde(default)]
    pub nostr: Option<NostrSection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputFormat {
    Markdown,
    Textile,
    Cook,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct ProfileSite {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "target", rename_all = "kebab-case")]
pub enum Publication {
    GithubPages {
        base_url: String,
        origin: String,
        base_path: String,
    },
    StandardSite {
        base_url: String,
        origin: String,
        base_path: String,
        #[serde(default)]
        did: Option<String>,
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
        #[serde(default)]
        pds: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HtmlTarget {
    pub name: String,
    pub output: String,
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub layout_rules: Vec<LayoutRule>,
    #[serde(default)]
    pub public: Option<bool>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub html_profile: Option<HtmlProfile>,
    #[serde(default)]
    pub sitemap: Option<TargetArtifact>,
    #[serde(default)]
    pub rss: Option<TargetRss>,
    #[serde(default)]
    pub llms: Option<TargetLlms>,
    #[serde(default)]
    pub head: Option<HeadDeclaration>,
    #[serde(rename = "static", default)]
    pub static_files: Option<StaticDir>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HtmlProfile {
    Html,
    Xhtml,
    Html4Strict,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LayoutRule {
    pub selector: String,
    pub layout: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TargetArtifact {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TargetRss {
    pub path: String,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TargetLlms {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct HeadDeclaration {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub ogp: HeadOgp,
    #[serde(default)]
    pub defaults: HeadFields,
    #[serde(default)]
    pub pages: Vec<HeadOverride>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeadOgp {
    #[default]
    Optional,
    Required,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct HeadFields {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub image: Option<HeadImage>,
    #[serde(default, rename = "type")]
    pub kind: Option<HeadPageType>,
    #[serde(default)]
    pub twitter_card: Option<TwitterCard>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HeadImage {
    pub source: HeadImageSource,
    pub path: String,
    pub alt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeadImageSource {
    Theme,
    Static,
    Content,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeadPageType {
    Website,
    Article,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TwitterCard {
    Summary,
    SummaryLargeImage,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HeadOverride {
    pub id: String,
    #[serde(default)]
    pub values: HeadFields,
    #[serde(default)]
    pub modified_time: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StaticDir {
    pub dir: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct ProfileEditions {
    #[serde(default)]
    pub ir: Option<Edition>,
    #[serde(default)]
    pub rag: Option<RagEdition>,
    #[serde(default)]
    pub context: Option<ContextEdition>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Edition {
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RagEdition {
    pub output: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub split_size: Option<u64>,
    #[serde(default)]
    pub bundles_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ContextEdition {
    pub output: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub split_size: Option<u64>,
}

fn present_optional<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NostrSection {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, deserialize_with = "present_optional")]
    pub pubkey: Option<String>,
    #[serde(default)]
    pub articles: Vec<String>,
    #[serde(default)]
    pub relays: Vec<String>,
    #[serde(default, deserialize_with = "present_optional")]
    pub timeout_ms: Option<u64>,
    #[serde(default, deserialize_with = "present_optional")]
    pub retries: Option<u64>,
    #[serde(default, deserialize_with = "present_optional")]
    pub auth: Option<NostrAuth>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NostrAuth {
    pub mode: String,
    pub relays: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileDecodeError {
    UnsupportedFormat(String),
    UnsupportedSchemaVersion(u32),
    Json(String),
}

impl core::fmt::Display for ProfileDecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedFormat(format) => {
                write!(f, "unsupported publication profile format `{format}`")
            }
            Self::UnsupportedSchemaVersion(v) => {
                write!(f, "unsupported publication-profile schema_version {v}")
            }
            Self::Json(e) => write!(f, "malformed publication profile: {e}"),
        }
    }
}

impl std::error::Error for ProfileDecodeError {}

/// Decode a schema-1 Boris publication profile. The version check is
/// explicit so an upstream schema bump cannot silently reinterpret paths.
pub fn decode_publication_profile(bytes: &[u8]) -> Result<PublicationProfile, ProfileDecodeError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| ProfileDecodeError::Json(e.to_string()))?;
    let format = value
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if format != PROFILE_FORMAT {
        return Err(ProfileDecodeError::UnsupportedFormat(format.into()));
    }
    let version = value
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if version != u64::from(PROFILE_SCHEMA_VERSION) {
        return Err(ProfileDecodeError::UnsupportedSchemaVersion(version as u32));
    }
    serde_json::from_value(value).map_err(|e| ProfileDecodeError::Json(e.to_string()))
}
