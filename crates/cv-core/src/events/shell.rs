//! Shell lane event payload (L2) — chrome-level facts, no lane logic.

use serde::{Deserialize, Serialize};

/// Terminal vocabulary for one orchestrated `boris-content-audit` attempt.
/// Exit 0 and exit 1 are both completed audits; usage, I/O/ownership, and
/// contract-input failures are distinct evidence classes rather than findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentAuditTerminal {
    Completed,
    CompletedNoSelectedFindings,
    CompletedWithSelectedFindings,
    UsageError,
    IoOrOwnershipError,
    ContractInputError,
    SystemFailure,
    /// A completion exit was paired with publication-inconsistent artifacts.
    ArtifactInconsistent,
    /// The completion report existed but failed the typed schema-v2 boundary.
    ReportDecodeFailure,
    Cancelled,
    Refused,
    WorkerFailed,
}

/// Activity evidence for one content-audit attempt. Paths are workspace-relative
/// evidence spellings when they belong to `.cv`; argv contains no secret-bearing
/// or free-form values because the engine adapter owns its construction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentAuditRunSummary {
    pub run_id: String,
    pub terminal: ContentAuditTerminal,
    pub detail: String,
    pub command: Vec<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    pub stderr_bytes: Option<u64>,
    pub stderr_sha256: Option<String>,
    pub stderr_path: Option<String>,
    pub report_path: Option<String>,
    pub evidence_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ShellEvent {
    /// Generic wake — the rune loop drains pending work.
    Wake,
    ModuleActivated {
        module: String,
    },
    /// A degraded runtime state was detected and disclosed.
    Degraded {
        reason: DegradedReason,
    },
    /// A shell-owned content-audit worker reached a terminal state.
    ContentAuditRun(ContentAuditRunSummary),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DegradedReason {
    EngineAbsent,
    EngineVersionMismatch {
        found: String,
        want: String,
    },
    /// The diagnostic build after a fatal native watch failure failed.
    EngineBuildFailing,
    WatchDead,
    StoreCorrupt,
    BuildFailed,
    /// The watch's initial build failed with a diagnostic Boris marks
    /// non-recoverable (e.g. `ELAYOUT` for a folder with no theme): the
    /// folder needs fixing, so a restarted watch would fail the same way.
    /// `code`/`message` are the first error diagnostic, verbatim.
    InitialBuildFailed {
        code: String,
        message: String,
    },
}
