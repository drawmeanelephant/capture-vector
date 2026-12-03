//! `boris-content-audit` pin metadata. The process adapter is the dependent
//! lane; this module deliberately carries only identity constants so build
//! tooling and the manifest drift apart loudly before that adapter exists.

/// The one content-audit runtime identity pin (mirrors the corresponding
/// fields in `fixtures/MANIFEST.toml` `[content_audit]`). Acquisition-only
/// facts such as the repository and Zig compiler evidence stay in the
/// manifest, as they do for the migration lab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentAuditPin {
    /// Full commit `scripts/fetch-content-audit.sh` builds and passes to the
    /// upstream build as its explicit VCS provenance token.
    pub commit: &'static str,
    /// What `--version` prints.
    pub tool_id: &'static str,
    /// Upstream audit implementation version, without the tool-name prefix.
    pub implementation_version: &'static str,
    pub build_info_format: &'static str,
    pub build_info_schema_version: &'static str,
    /// Boris grammar release tag carried by schema-v2 report metadata.
    pub boris_grammar_pin: &'static str,
}

pub const PINNED: ContentAuditPin = ContentAuditPin {
    commit: "9dfec1a9cf3d359c83ef24306ffe40cc7a29a216",
    tool_id: "boris-content-audit/0.2.0",
    implementation_version: "0.2.0",
    build_info_format: "boris-content-audit-build-info",
    build_info_schema_version: "1",
    boris_grammar_pin: "v2026.11.0",
};
