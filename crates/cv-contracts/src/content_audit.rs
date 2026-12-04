//! `boris-content-audit` report mirrors.
//!
//! Schema v2 (`report.v2.json`) is the application's structured evidence
//! surface. Schema v1 (`report.json`) is mirrored only as the strict
//! previous-report input accepted by delta comparison; its comma-encoded
//! source coverage remains opaque here and must not become product logic.
//!
//! The decode boundary is keyed by `format_id == "boris-content-audit"` and
//! the exact schema version. Additive object fields survive in `extra`;
//! values outside a known vocabulary decode to typed `Unknown` variants.
//! Wrong format, schema, or tool families are typed errors rather than
//! best-effort decodes.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

type Extra = serde_json::Map<String, serde_json::Value>;

pub const FORMAT_ID: &str = "boris-content-audit";
pub const V1_SCHEMA_VERSION: u32 = 1;
pub const V2_SCHEMA_VERSION: u32 = 2;
pub const TOOL_ID: &str = "boris-content-audit";
pub const TOOL_RELEASE_PREFIX: &str = "boris-content-audit/";

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+,
            Unknown(String),
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $wire),+,
                    Self::Unknown(s) => s,
                }
            }

            pub fn is_unknown(&self) -> bool {
                matches!(self, Self::Unknown(_))
            }

            fn from_name(s: String) -> Self {
                match s.as_str() {
                    $($wire => Self::$variant),+,
                    _ => Self::Unknown(s),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                String::deserialize(d).map(Self::from_name)
            }
        }
    };
}

string_enum!(AuditMode {
    Poetry => "poetry",
});

string_enum!(PageFamily {
    Markdown => "markdown",
    Textile => "textile",
    Cooklang => "cooklang",
});

string_enum!(IdentityCompleteness {
    Global => "global",
});

string_enum!(ScopeType {
    All => "all",
    SourceCollectionAndMappedPoetry => "source_collection_and_mapped_poetry",
});

string_enum!(ScopeTotals {
    Global => "global",
    Scoped => "scoped",
});

string_enum!(CoverageState {
    Missing => "missing",
    PresentEmpty => "present_empty",
    PresentPlaceholder => "present_placeholder",
    PresentSubstantive => "present_substantive",
    AmbiguousMapping => "ambiguous_mapping",
    Malformed => "malformed",
});

string_enum!(AlignmentStatus {
    Mapped => "mapped",
    Orphan => "orphan",
    Ambiguous => "ambiguous",
    DuplicateMapping => "duplicate_mapping",
    MappingDisagreement => "mapping_disagreement",
    MissingTarget => "missing_target",
    MalformedRecord => "malformed_record",
});

string_enum!(EvidenceKind {
    Parent => "parent",
    Relation => "relation",
    Policy => "policy",
});

string_enum!(RecordKind {
    Source => "source",
    Poetry => "poetry",
    Other => "other",
});

string_enum!(ExceptionSeverity {
    Structural => "structural",
    Finding => "finding",
    Info => "info",
});

string_enum!(ExceptionRule {
    CollectionRoleOverlap => "collection_role_overlap",
    UnreadableFile => "unreadable_file",
    UnregisteredPoetryShape => "unregistered_poetry_shape",
    LegacyField => "legacy_field",
    DuplicateId => "duplicate_id",
    MalformedRecord => "malformed_record",
    StaleExactMappingKey => "stale_exact_mapping_key",
    AmbiguousMapping => "ambiguous_mapping",
    MappingKeyNotPoetry => "mapping_key_not_poetry",
    MissingPolicyTarget => "missing_policy_target",
    MappingTargetNotSource => "mapping_target_not_source",
    MappingTargetIneligible => "mapping_target_ineligible",
    DeadReference => "dead_reference",
    MissingTarget => "missing_target",
    DuplicateMapping => "duplicate_mapping",
    MappingDisagreement => "mapping_disagreement",
    DuplicateCoverage => "duplicate_coverage",
});

string_enum!(DeltaKind {
    AddedRecord => "added_record",
    RemovedRecord => "removed_record",
    CoverageChanged => "coverage_changed",
    VerseChanged => "verse_changed",
    MappingChanged => "mapping_changed",
    PlaceholderToSubstantive => "placeholder_to_substantive",
    NewlyOrphaned => "newly_orphaned",
    NewlyResolved => "newly_resolved",
});

string_enum!(VerseShapeKind {
    LineBlock => "line_block",
});

/// Why an audit report did not decode at the contract boundary.
#[derive(Debug)]
pub enum DecodeError {
    /// Not JSON, or a typed field has the wrong shape.
    Json(serde_json::Error),
    /// `format_id` is not `boris-content-audit`.
    UnknownFormat {
        document: &'static str,
        format: String,
    },
    /// A known format at a schema version this crate does not mirror.
    UnsupportedSchemaVersion {
        document: &'static str,
        format: String,
        found: u64,
        supported: u32,
    },
    /// The schema-v2 tool provenance names another tool family.
    UnknownToolFamily {
        document: &'static str,
        field: &'static str,
        value: String,
    },
    /// `tool.version` and `tool.release_id` disagree inside schema v2.
    InconsistentToolProvenance {
        document: &'static str,
        version: String,
        release_id: String,
    },
    /// Schema-v2 input carries a combination the pinned emitter cannot write.
    InvalidV2Report(String),
    /// Schema-v1 previous-report input lacks part of its strict shape.
    InvalidPreviousReport(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => write!(f, "content-audit report is not valid: {e}"),
            Self::UnknownFormat { document, format } => {
                write!(f, "{document} format_id {format:?} is not {FORMAT_ID:?}")
            }
            Self::UnsupportedSchemaVersion {
                document,
                format,
                found,
                supported,
            } => write!(
                f,
                "{document} {format} schema_version {found} is not supported (known: {supported})"
            ),
            Self::UnknownToolFamily {
                document,
                field,
                value,
            } => write!(
                f,
                "{document} tool provenance field {field} {value:?} is not in the {TOOL_ID} family"
            ),
            Self::InconsistentToolProvenance {
                document,
                version,
                release_id,
            } => write!(
                f,
                "{document} tool.release_id {release_id:?} does not match tool.version {version:?}"
            ),
            Self::InvalidV2Report(detail) => {
                write!(f, "schema-v2 report is malformed: {detail}")
            }
            Self::InvalidPreviousReport(detail) => {
                write!(f, "schema-v1 previous report is malformed: {detail}")
            }
        }
    }
}

impl std::error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for DecodeError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

#[derive(Deserialize)]
struct Header {
    format_id: String,
    schema_version: u64,
}

fn check_key(document: &'static str, supported: u32, bytes: &[u8]) -> Result<(), DecodeError> {
    let header: Header = serde_json::from_slice(bytes)?;
    if header.format_id != FORMAT_ID {
        return Err(DecodeError::UnknownFormat {
            document,
            format: header.format_id,
        });
    }
    if header.schema_version != u64::from(supported) {
        return Err(DecodeError::UnsupportedSchemaVersion {
            document,
            format: header.format_id,
            found: header.schema_version,
            supported,
        });
    }
    Ok(())
}

fn decode_keyed<T: DeserializeOwned>(
    document: &'static str,
    supported: u32,
    bytes: &[u8],
) -> Result<T, DecodeError> {
    check_key(document, supported, bytes)?;
    Ok(serde_json::from_slice(bytes)?)
}

fn required_nullable<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}

fn optional_non_null<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let value = serde_json::Value::deserialize(d)?;
    if value.is_null() {
        return Err(serde::de::Error::custom(
            "explicit null is not valid for a conditional key; omit the key instead",
        ));
    }
    T::deserialize(value)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolProvenance {
    pub id: String,
    pub version: String,
    pub release_id: String,
    pub boris_grammar_pin: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub completeness: IdentityCompleteness,
    pub duplicate_canonical_ids: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    #[serde(rename = "type")]
    pub type_name: ScopeType,
    pub totals: ScopeTotals,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collections: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub records_discovered: u64,
    pub source_records: u64,
    pub poetry_records: u64,
    pub other_records: u64,
    pub excluded_records: u64,
    pub mapped_poetry: u64,
    pub orphan_poetry: u64,
    pub ambiguous_poetry: u64,
    pub malformed_records: u64,
    pub dead_references: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerseTotals {
    #[serde(rename = "type")]
    pub type_name: String,
    pub records: u64,
    pub verse_units: u64,
    pub placeholder_units: u64,
    pub substantive_units: u64,
    pub malformed_units: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageRollup {
    pub collection: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub expected: u64,
    pub present_empty: u64,
    pub present_placeholder: u64,
    pub present_substantive: u64,
    pub missing: u64,
    pub ambiguous_mapping: u64,
    pub malformed: u64,
    pub structural: u64,
    pub substantive: u64,
    pub placeholder_only: u64,
    pub missing_coverage: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Density {
    #[serde(rename = "type")]
    pub type_name: String,
    pub distribution: Vec<DensityDistribution>,
    pub in_band_records: u64,
    pub out_of_band_records: u64,
    pub lowest_count: u64,
    pub lowest: Vec<String>,
    pub highest_count: u64,
    pub highest: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DensityDistribution {
    pub unit_count: u64,
    pub record_count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alignment {
    pub counts: AlignmentCounts,
    pub records: Vec<AlignmentRecord>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlignmentCounts {
    pub mapped: u64,
    pub orphan: u64,
    pub ambiguous: u64,
    pub duplicate_mapping: u64,
    pub mapping_disagreement: u64,
    pub missing_target: u64,
    pub malformed_record: u64,
    pub dead_reference: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlignmentRecord {
    pub id: String,
    pub status: AlignmentStatus,
    #[serde(deserialize_with = "required_nullable")]
    pub owner: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExceptionV2 {
    pub rule_id: ExceptionRule,
    pub severity: ExceptionSeverity,
    pub subject: String,
    pub participants: Vec<ExceptionParticipant>,
    pub detail: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExceptionParticipant {
    pub role: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MissingCoverage {
    pub owner: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub state: CoverageState,
    pub collection: String,
    pub source_path: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageForType {
    #[serde(rename = "type")]
    pub type_name: String,
    pub state: CoverageState,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerseShape {
    pub kind: VerseShapeKind,
    pub lines: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MalformedUnitDetail {
    pub source_path: String,
    pub unit_index: u64,
    pub start_line: u64,
    pub end_line: u64,
    pub expected_shape: VerseShape,
    pub observed_shape: VerseShape,
    pub excerpt: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordV2 {
    #[serde(deserialize_with = "required_nullable")]
    pub id: Option<String>,
    pub kind: RecordKind,
    pub collection: String,
    pub source_path: String,
    #[serde(deserialize_with = "required_nullable")]
    pub status: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub poetry_type: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub alignment: Option<AlignmentStatus>,
    #[serde(deserialize_with = "required_nullable")]
    pub owner: Option<String>,
    pub evidence: Vec<EvidenceKind>,
    pub verse_units: u64,
    pub placeholder_units: u64,
    pub substantive_units: u64,
    pub malformed_units: u64,
    pub malformed_unit_details: Vec<MalformedUnitDetail>,
    pub density_in_band: bool,
    #[serde(deserialize_with = "required_nullable")]
    pub coverage: Option<Vec<CoverageForType>>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeltaV2 {
    pub present: bool,
    pub previous_schema_version: u32,
    pub previous_policy_digest: String,
    pub changes: Vec<DeltaRowV2>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeltaRowV2 {
    pub kind: DeltaKind,
    #[serde(deserialize_with = "required_nullable")]
    pub record_id: Option<String>,
    pub source_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_coverage: Option<Vec<CoverageForType>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_coverage: Option<Vec<CoverageForType>>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Structured schema-v2 `report.v2.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportV2 {
    pub format_id: String,
    pub schema_version: u32,
    pub tool: ToolProvenance,
    pub page_family: PageFamily,
    pub mode: AuditMode,
    pub source_root_label: String,
    #[serde(deserialize_with = "required_nullable")]
    pub source_revision: Option<String>,
    pub policy_digest: String,
    pub collection_filter: Vec<String>,
    pub identity: Identity,
    pub scope: Scope,
    pub totals: Totals,
    pub verse_totals: Vec<VerseTotals>,
    pub coverage_overall: CoverageRollup,
    pub coverage_by_collection: Vec<CoverageRollup>,
    pub coverage_by_type: Vec<CoverageRollup>,
    pub density: Vec<Density>,
    pub alignment: Alignment,
    pub exceptions: Vec<ExceptionV2>,
    pub missing_coverage: Vec<MissingCoverage>,
    pub records: Vec<RecordV2>,
    #[serde(deserialize_with = "required_nullable")]
    pub delta: Option<DeltaV2>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl ReportV2 {
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        const DOCUMENT: &str = "report.v2.json";
        let report: Self = decode_keyed(DOCUMENT, V2_SCHEMA_VERSION, bytes)?;
        if report.tool.id != TOOL_ID {
            return Err(DecodeError::UnknownToolFamily {
                document: DOCUMENT,
                field: "tool.id",
                value: report.tool.id,
            });
        }
        if !report.tool.release_id.starts_with(TOOL_RELEASE_PREFIX) {
            return Err(DecodeError::UnknownToolFamily {
                document: DOCUMENT,
                field: "tool.release_id",
                value: report.tool.release_id,
            });
        }
        let expected_release = format!("{TOOL_RELEASE_PREFIX}{}", report.tool.version);
        if report.tool.release_id != expected_release {
            return Err(DecodeError::InconsistentToolProvenance {
                document: DOCUMENT,
                version: report.tool.version,
                release_id: report.tool.release_id,
            });
        }
        for (index, record) in report.records.iter().enumerate() {
            let invalid_coverage = match (&record.kind, record.coverage.is_some()) {
                (RecordKind::Source, false) => Some("is null for a source row"),
                (RecordKind::Poetry | RecordKind::Other, true) => {
                    Some("is not null for a non-source row")
                }
                _ => None,
            };
            if let Some(detail) = invalid_coverage {
                return Err(DecodeError::InvalidV2Report(format!(
                    "records[{index}].coverage {detail}"
                )));
            }
        }
        Ok(report)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExceptionV1 {
    pub kind: ExceptionRule,
    pub severity: ExceptionSeverity,
    pub record_id: String,
    pub detail: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordV1 {
    pub id: Option<String>,
    pub kind: RecordKind,
    pub collection: String,
    pub source_path: String,
    pub status: Option<String>,
    pub poetry_type: Option<String>,
    pub alignment: Option<AlignmentStatus>,
    pub owner: Option<String>,
    pub evidence: Vec<EvidenceKind>,
    pub verse_units: u64,
    pub placeholder_units: u64,
    pub substantive_units: u64,
    pub malformed_units: u64,
    pub density_in_band: bool,
    /// Legacy comma-encoded coverage for source rows; `None` is JSON null.
    /// This is deliberately opaque: parse it only inside the upstream tool's
    /// compatibility validation, never as product evidence.
    pub coverage: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeltaV1 {
    pub present: bool,
    pub previous_schema_version: u32,
    pub previous_policy_digest: String,
    pub changes: Vec<DeltaRowV1>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeltaRowV1 {
    pub kind: DeltaKind,
    pub record_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Schema-v1 `report.json`, mirrored only as a previous-report delta input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviousReport {
    pub format_id: String,
    pub schema_version: u32,
    pub tool_version: String,
    pub mode: AuditMode,
    pub source_root_label: String,
    pub source_revision: Option<String>,
    pub policy_digest: String,
    pub collection_filter: Vec<String>,
    #[serde(
        default,
        deserialize_with = "optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub identity: Option<Identity>,
    pub scope: Scope,
    pub totals: Totals,
    pub verse_totals: Vec<VerseTotals>,
    pub coverage_overall: CoverageRollup,
    pub coverage_by_collection: Vec<CoverageRollup>,
    pub coverage_by_type: Vec<CoverageRollup>,
    pub density: Vec<Density>,
    pub alignment: Alignment,
    pub exceptions: Vec<ExceptionV1>,
    pub records: Vec<RecordV1>,
    pub delta: Option<DeltaV1>,
    #[serde(flatten)]
    pub extra: Extra,
}

const PREVIOUS_EXCEPTION_KEYS: &[&str] = &["kind", "severity", "record_id", "detail"];
const PREVIOUS_RECORD_KEYS: &[&str] = &[
    "id",
    "kind",
    "collection",
    "source_path",
    "status",
    "poetry_type",
    "alignment",
    "owner",
    "evidence",
    "verse_units",
    "placeholder_units",
    "substantive_units",
    "malformed_units",
    "density_in_band",
    "coverage",
];

fn require_keys(row: &serde_json::Value, keys: &[&str], what: &str) -> Result<(), DecodeError> {
    let object = row
        .as_object()
        .ok_or_else(|| DecodeError::InvalidPreviousReport(format!("{what} is not an object")))?;
    for key in keys {
        if !object.contains_key(*key) {
            return Err(DecodeError::InvalidPreviousReport(format!(
                "{what} is missing required key {key:?}"
            )));
        }
    }
    Ok(())
}

fn validate_previous_keys(value: &serde_json::Value) -> Result<(), DecodeError> {
    let exceptions = value
        .get("exceptions")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            DecodeError::InvalidPreviousReport("exceptions is missing or not an array".into())
        })?;
    for (index, row) in exceptions.iter().enumerate() {
        require_keys(
            row,
            PREVIOUS_EXCEPTION_KEYS,
            &format!("exceptions[{index}]"),
        )?;
    }
    let records = value
        .get("records")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            DecodeError::InvalidPreviousReport("records is missing or not an array".into())
        })?;
    for (index, row) in records.iter().enumerate() {
        require_keys(row, PREVIOUS_RECORD_KEYS, &format!("records[{index}]"))?;
    }
    Ok(())
}

/// The compatibility identity a schema-v1 report must carry to be delta input
/// for one current run. The upstream binary remains the authority; this check
/// rejects incompatible input before the adapter ever passes the original
/// bytes back to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaIdentity {
    pub source_root_label: String,
    pub policy_digest: String,
    pub collection_filter: Vec<String>,
}

/// Why a decoded schema-v1 report is not valid previous-report input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaValidationError {
    ModeMismatch {
        found: String,
    },
    SourceRootMismatch {
        expected: String,
        found: String,
    },
    PolicyIdentityMismatch,
    CollectionFilterMismatch {
        expected: Vec<String>,
        found: Vec<String>,
    },
    MalformedPreviousReport(String),
}

impl std::fmt::Display for DeltaValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ModeMismatch { found } => {
                write!(f, "previous report mode {found:?} is not poetry")
            }
            Self::SourceRootMismatch { expected, found } => write!(
                f,
                "previous report source root {found:?} does not match {expected:?}"
            ),
            Self::PolicyIdentityMismatch => write!(f, "previous report policy digest differs"),
            Self::CollectionFilterMismatch { expected, found } => write!(
                f,
                "previous report collection filter {found:?} does not match {expected:?}"
            ),
            Self::MalformedPreviousReport(detail) => {
                write!(f, "previous report is malformed: {detail}")
            }
        }
    }
}

impl std::error::Error for DeltaValidationError {}

impl PreviousReport {
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        check_key("report.json", V1_SCHEMA_VERSION, bytes)?;
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        validate_previous_keys(&value)?;
        Ok(serde_json::from_slice(bytes)?)
    }

    /// Validate the strict report shape and the compatibility metadata that
    /// upstream delta comparison can check without parsing the policy. The
    /// legacy comma-encoded coverage string is deliberately not interpreted.
    pub fn validate_for_delta(&self, expected: &DeltaIdentity) -> Result<(), DeltaValidationError> {
        self.validate_strict_shape()?;
        if self.mode != AuditMode::Poetry {
            return Err(DeltaValidationError::ModeMismatch {
                found: self.mode.as_str().to_string(),
            });
        }
        if self.source_root_label != expected.source_root_label {
            return Err(DeltaValidationError::SourceRootMismatch {
                expected: expected.source_root_label.clone(),
                found: self.source_root_label.clone(),
            });
        }
        if self.policy_digest != expected.policy_digest {
            return Err(DeltaValidationError::PolicyIdentityMismatch);
        }
        let mut found = self.collection_filter.clone();
        let mut wanted = expected.collection_filter.clone();
        found.sort();
        wanted.sort();
        if found != wanted {
            return Err(DeltaValidationError::CollectionFilterMismatch {
                expected: wanted,
                found,
            });
        }
        Ok(())
    }

    fn validate_strict_shape(&self) -> Result<(), DeltaValidationError> {
        if let Some(identity) = &self.identity
            && identity.completeness != IdentityCompleteness::Global
        {
            return Err(DeltaValidationError::MalformedPreviousReport(
                "identity.completeness is not global".into(),
            ));
        }
        for (index, exception) in self.exceptions.iter().enumerate() {
            if exception.severity.is_unknown() {
                return Err(DeltaValidationError::MalformedPreviousReport(format!(
                    "exceptions[{index}].severity is outside the schema-v1 vocabulary"
                )));
            }
        }
        let mut paths = std::collections::BTreeSet::new();
        for (index, record) in self.records.iter().enumerate() {
            for (field, value) in [
                ("verse_units", record.verse_units),
                ("placeholder_units", record.placeholder_units),
                ("substantive_units", record.substantive_units),
                ("malformed_units", record.malformed_units),
            ] {
                if value > i64::MAX as u64 {
                    return Err(DeltaValidationError::MalformedPreviousReport(format!(
                        "records[{index}].{field} is outside the upstream JSON integer range"
                    )));
                }
            }
            if record.kind.is_unknown() {
                return Err(DeltaValidationError::MalformedPreviousReport(format!(
                    "records[{index}].kind is outside the schema-v1 vocabulary"
                )));
            }
            if record
                .alignment
                .as_ref()
                .is_some_and(AlignmentStatus::is_unknown)
            {
                return Err(DeltaValidationError::MalformedPreviousReport(format!(
                    "records[{index}].alignment is outside the schema-v1 vocabulary"
                )));
            }
            if record.evidence.iter().any(EvidenceKind::is_unknown) {
                return Err(DeltaValidationError::MalformedPreviousReport(format!(
                    "records[{index}].evidence is outside the schema-v1 vocabulary"
                )));
            }
            match record.kind {
                RecordKind::Source if record.coverage.is_none() => {
                    return Err(DeltaValidationError::MalformedPreviousReport(format!(
                        "records[{index}].coverage is not a source coverage string"
                    )));
                }
                RecordKind::Poetry | RecordKind::Other if record.coverage.is_some() => {
                    return Err(DeltaValidationError::MalformedPreviousReport(format!(
                        "records[{index}].coverage is not null for a non-source row"
                    )));
                }
                _ => {}
            }
            if !paths.insert(record.source_path.as_str()) {
                return Err(DeltaValidationError::MalformedPreviousReport(format!(
                    "records[{index}].source_path {:?} is duplicated",
                    record.source_path
                )));
            }
        }
        Ok(())
    }
}
