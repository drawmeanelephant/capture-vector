//! `fixtures/MANIFEST.toml` — Engine-owned pin of every capture:
//! per-file sha256 + engine version + capture command. Format carries
//! its own `schema_version`.

use std::collections::BTreeMap;
use std::path::Path;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug)]
pub struct Manifest {
    pub schema_version: u32,
    /// Raw `boris --build-info` JSON recorded at capture time.
    pub engine_version: String,
    pub capture_command: String,
    pub captured: String,
    /// `[migration_lab]`: the pinned `boris-migration-lab` build.
    pub migration_lab: Option<MigrationLabPin>,
    /// `[content_audit]`: the pinned `boris-content-audit` build.
    pub content_audit: Option<ContentAuditPin>,
    /// `[content_audit_captures]`: how `captures/content-audit/` was recorded.
    pub content_audit_captures: Option<ContentAuditCaptures>,
    /// `[lab_captures]`: how `captures/lab/` was recorded.
    pub lab_captures: Option<LabCaptures>,
    /// `captures/<corpus>/<verb>/<file>`, `corpus-src/…`, or (from
    /// `[lab_captures.files]`) `captures/lab/<mode>/…` → sha256 hex.
    files: BTreeMap<String, String>,
}

/// Where `scripts/fetch-migration-lab.sh` builds the lab from, and what
/// the built binary must print for `--version`. `zig_version` is the
/// Zig compiler version recorded in the original tool pin; capture
/// metadata does not record the Zig compiler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationLabPin {
    pub repo: String,
    /// Full 40-hex commit.
    pub commit: String,
    pub tool_id: String,
    pub zig_series: String,
    pub zig_version: String,
}

/// Where `scripts/fetch-content-audit.sh` builds the source-content audit
/// tool from, plus the machine-readable provenance contract the built binary
/// must print. `boris_grammar_pin` is report metadata; it is not a Boris
/// product compatibility version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentAuditPin {
    pub repo: String,
    /// Full 40-hex commit.
    pub commit: String,
    /// Exact `--version` release id.
    pub tool_id: String,
    /// Upstream audit implementation version, without the tool-name prefix.
    pub implementation_version: String,
    pub build_info_format: String,
    pub build_info_schema_version: String,
    pub boris_grammar_pin: String,
    pub zig_series: String,
    pub zig_version: String,
}

struct ZigToolPinParts {
    repo: String,
    commit: String,
    tool_id: String,
    zig_series: String,
    zig_version: String,
}

fn numeric_part(part: &str) -> bool {
    !part.is_empty()
        && part.bytes().all(|b| b.is_ascii_digit())
        && (part == "0" || !part.starts_with('0'))
}

fn zig_release_series(version: &str) -> Option<String> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() != 3 || !parts.iter().all(|part| numeric_part(part)) {
        return None;
    }
    Some(format!("{}.{}", parts[0], parts[1]))
}

fn valid_zig_series(series: &str) -> bool {
    let parts: Vec<&str> = series.split('.').collect();
    parts.len() == 2 && parts.iter().all(|part| numeric_part(part))
}

fn full_lowercase_40hex(commit: &str) -> bool {
    commit.len() == 40
        && commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn required_string(t: &toml::Table, section: &str, key: &str) -> String {
    t.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| panic!("MANIFEST.toml [{section}] missing `{key}`"))
        .to_string()
}

fn parse_zig_tool_pin(t: &toml::Table, section: &str) -> ZigToolPinParts {
    let zig_version = required_string(t, section, "zig_version");
    let version_series = zig_release_series(&zig_version).unwrap_or_else(|| {
        panic!("MANIFEST.toml [{section}] `zig_version` is not a release semver: `{zig_version}`")
    });
    let zig_series = match t.get("zig_series") {
        None => version_series,
        Some(value) => {
            let series = value.as_str().unwrap_or_else(|| {
                panic!("MANIFEST.toml [{section}] `zig_series` is not a string")
            });
            if !valid_zig_series(series) {
                panic!(
                    "MANIFEST.toml [{section}] `zig_series` is not a major.minor series: `{series}`"
                );
            }
            if series != version_series {
                panic!(
                    "MANIFEST.toml [{section}] `zig_series` `{series}` does not match `zig_version` `{zig_version}` major.minor `{version_series}`"
                );
            }
            series.to_string()
        }
    };
    let commit = required_string(t, section, "commit");
    if !full_lowercase_40hex(&commit) {
        panic!(
            "MANIFEST.toml [{section}] `commit` is not a full lowercase 40-hex git commit id: `{commit}`"
        );
    }
    ZigToolPinParts {
        repo: required_string(t, section, "repo"),
        commit,
        tool_id: required_string(t, section, "tool_id"),
        zig_series,
        zig_version,
    }
}

impl MigrationLabPin {
    fn parse(t: &toml::Table) -> Self {
        let parts = parse_zig_tool_pin(t, "migration_lab");
        Self {
            repo: parts.repo,
            commit: parts.commit,
            tool_id: parts.tool_id,
            zig_series: parts.zig_series,
            zig_version: parts.zig_version,
        }
    }
}

impl ContentAuditPin {
    fn parse(t: &toml::Table) -> Self {
        const SECTION: &str = "content_audit";
        let parts = parse_zig_tool_pin(t, SECTION);
        let implementation_version = required_string(t, SECTION, "implementation_version");
        let expected_tool_id = format!("boris-content-audit/{implementation_version}");
        if parts.tool_id != expected_tool_id {
            panic!(
                "MANIFEST.toml [content_audit] `tool_id` `{}` does not match `implementation_version` `{implementation_version}`",
                parts.tool_id
            );
        }
        Self {
            repo: parts.repo,
            commit: parts.commit,
            tool_id: parts.tool_id,
            implementation_version,
            build_info_format: required_string(t, SECTION, "build_info_format"),
            build_info_schema_version: required_string(t, SECTION, "build_info_schema_version"),
            boris_grammar_pin: required_string(t, SECTION, "boris_grammar_pin"),
            zig_series: parts.zig_series,
            zig_version: parts.zig_version,
        }
    }
}

/// `[content_audit_captures]`, written by
/// `scripts/capture-content-audit-fixtures.sh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentAuditCaptures {
    /// `--version` of the audit tool that ran; must match `[content_audit]`.
    pub tool_id: String,
    pub commit: String,
    /// The token that replaced each run's scratch root.
    pub capture_root: String,
    pub capture_command: String,
}

impl ContentAuditCaptures {
    fn parse(t: &toml::Table) -> Self {
        let get = |k: &str| -> String {
            t.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("MANIFEST.toml [content_audit_captures] missing `{k}`"))
                .to_string()
        };
        Self {
            tool_id: get("tool_id"),
            commit: get("commit"),
            capture_root: get("capture_root"),
            capture_command: get("capture_command"),
        }
    }
}

/// `[lab_captures]`, written by `scripts/capture-lab-fixtures.sh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabCaptures {
    /// `--version` of the lab that ran; must match `[migration_lab]`.
    pub tool_id: String,
    pub commit: String,
    /// `boris --build-info` of the Boris that built link-audit's input.
    pub boris_build_info: String,
    /// The token that replaced each run's scratch root.
    pub capture_root: String,
    pub capture_command: String,
}

impl LabCaptures {
    fn parse(t: &toml::Table) -> Self {
        let get = |k: &str| -> String {
            t.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("MANIFEST.toml [lab_captures] missing `{k}`"))
                .to_string()
        };
        Self {
            tool_id: get("tool_id"),
            commit: get("commit"),
            boris_build_info: get("boris_build_info"),
            capture_root: get("capture_root"),
            capture_command: get("capture_command"),
        }
    }
}

impl Manifest {
    pub fn load(path: &Path) -> Self {
        let raw = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("MANIFEST.toml unreadable at {path:?}: {e}"));
        Self::parse(&raw)
    }

    pub fn parse(raw: &str) -> Self {
        let table: toml::Table = raw.parse().expect("MANIFEST.toml is not valid TOML");
        let mut files = BTreeMap::new();
        let get = |k: &str| -> String {
            table
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("MANIFEST.toml missing `{k}`"))
                .to_string()
        };
        for (k, v) in &table {
            if matches!(
                k.as_str(),
                "schema_version" | "engine_version" | "capture_command" | "captured"
            ) {
                continue;
            }
            if let Some(sha) = v.as_str() {
                files.insert(k.clone(), sha.to_string());
            }
        }
        let lab_captures = table.get("lab_captures").map(|v| {
            let t = v
                .as_table()
                .expect("MANIFEST.toml `lab_captures` is not a table");
            let pinned = t
                .get("files")
                .and_then(|f| f.as_table())
                .expect("MANIFEST.toml [lab_captures.files] missing");
            for (k, v) in pinned {
                let sha = v
                    .as_str()
                    .unwrap_or_else(|| panic!("[lab_captures.files] {k} is not a string"));
                files.insert(k.clone(), sha.to_string());
            }
            LabCaptures::parse(t)
        });
        let content_audit_captures = table.get("content_audit_captures").map(|v| {
            let t = v
                .as_table()
                .expect("MANIFEST.toml `content_audit_captures` is not a table");
            let pinned = t
                .get("files")
                .and_then(|f| f.as_table())
                .expect("MANIFEST.toml [content_audit_captures.files] missing");
            for (k, v) in pinned {
                let sha = v.as_str().unwrap_or_else(|| {
                    panic!("[content_audit_captures.files] {k} is not a string")
                });
                files.insert(k.clone(), sha.to_string());
            }
            ContentAuditCaptures::parse(t)
        });
        let schema_version = table
            .get("schema_version")
            .and_then(|v| v.as_integer())
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        assert_eq!(
            schema_version, SCHEMA_VERSION,
            "fixture format schema_version {schema_version} unsupported"
        );
        Self {
            schema_version,
            engine_version: get("engine_version"),
            capture_command: get("capture_command"),
            captured: get("captured"),
            migration_lab: table.get("migration_lab").map(|v| {
                MigrationLabPin::parse(
                    v.as_table()
                        .expect("MANIFEST.toml `migration_lab` is not a table"),
                )
            }),
            content_audit: table.get("content_audit").map(|v| {
                ContentAuditPin::parse(
                    v.as_table()
                        .expect("MANIFEST.toml `content_audit` is not a table"),
                )
            }),
            content_audit_captures,
            lab_captures,
            files,
        }
    }

    /// Every pinned path.
    pub fn pinned_files(&self) -> impl Iterator<Item = (&String, &String)> {
        self.files.iter()
    }

    /// Verify `bytes` against the pinned sha256 for `rel`.
    pub fn verify(&self, rel: &str, bytes: &[u8]) -> Result<(), String> {
        let want = self
            .files
            .get(rel)
            .ok_or_else(|| format!("{rel} not pinned in MANIFEST.toml"))?;
        let got = crate::sha256_hex(bytes);
        if &got == want {
            Ok(())
        } else {
            Err(format!("sha256 mismatch for {rel}: got {got}, want {want}"))
        }
    }
}
