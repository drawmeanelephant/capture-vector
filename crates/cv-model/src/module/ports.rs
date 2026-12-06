//! Capability ports a lane may expose beside its core mailbox contract.
//!
//! A port is visible to the shell only when the lane registers it through
//! [`super::ModuleRegistration`]. There is no universal no-op implementation
//! to audit: a lane without viewport input, import handoff, dialogs, or any
//! other port simply does not present that trait object to the registry.

use super::{Link, ProjectSnapshot};
use crate::command::{CommandSpec, ContentAuditJob, ImportJob, Intent};
use crate::dialog::DialogAnswer;
use crate::viewport::{ViewportInput, ViewportInputOutcome, ViewportModel};
use cv_core::events::Envelope;
use cv_core::id::{NounAttrRow, NounId};

/// Committed-event ingestion. `take_owed` belongs to the same port because
/// those intents are produced as a consequence of ingestion.
pub trait EventIngestPort {
    /// Apply one committed envelope; return true when visible state changed.
    fn ingest(&mut self, env: &Envelope) -> bool;

    /// Apply one committed envelope together with its causal delivery stamp.
    /// Modules whose presentation is causally ordered override this; the
    /// default preserves the ordinary envelope-only contract.
    fn ingest_stamped(&mut self, env: &Envelope, _causal: u64) -> bool {
        self.ingest(env)
    }

    /// Intents an `ingest` left owing (a finished run closes its progress
    /// dialog); the shell applies them after each commit.
    fn take_owed(&mut self) -> Vec<Intent> {
        Vec::new()
    }
}

/// Project-snapshot resync.
pub trait SnapshotLoadPort {
    /// Resync from a project snapshot. Returns whether state changed.
    fn load(&mut self, snap: &ProjectSnapshot) -> bool;

    fn take_owed(&mut self) -> Vec<Intent> {
        Vec::new()
    }
}

/// A hook for lanes backed by refreshable composition-root evidence.
pub trait ActivationPort {
    /// The shell is showing this module. The hook produces no events or intents.
    fn activated(&mut self);
}

/// Row-to-noun identity projection.
pub trait NounProjectionPort {
    fn noun(&self, key: &str) -> Option<NounId>;
}

/// Reverse lookup for nouns whose row key is not stable across lane
/// mutations (a page path moves; its StableId does not).
pub trait StableNounProjectionPort: NounProjectionPort {
    fn key_for(&self, noun: &NounId) -> Option<String>;
}

/// Uniform attribute projection of every noun this module owns.
pub trait NounAttrProjectionPort: NounProjectionPort {
    fn attr_rows(&self) -> Vec<NounAttrRow>;
}

/// Selection input consumed by verbs, viewport focus, or command enablement.
pub trait SelectionInputPort {
    /// The primary selection's row key, kept current as selection changes and
    /// re-told just before `run` (`None` when nothing is selected).
    fn select(&mut self, key: Option<&str>);
}

/// Lane-owned verbs for the palette. Ids are `<module id>.<verb>`.
pub trait CommandPort {
    fn commands(&self) -> Vec<CommandSpec>;

    fn row_actions(&self, _key: &str) -> Vec<CommandSpec> {
        Vec::new()
    }

    fn run(&mut self, command: &str) -> Vec<Intent>;
}

/// Answers to dialogs this module asked for with `Intent::Dialog`.
pub trait DialogPort: CommandPort {
    /// `command` is the asking command spec's id.
    fn answer(&mut self, command: &str, answer: &DialogAnswer) -> Vec<Intent>;
}

/// Bounded spatial viewport rendering and canvas input.
pub trait ViewportPort {
    /// Whether this nav exposes a bounded spatial viewport in place of the
    /// generic reading pane. This is a view-grammar capability flag, not a
    /// module-identity hook.
    fn has_viewport(&self, nav: Option<&str>) -> bool;

    /// The bounded viewport projection for this nav. Implementations must
    /// already have applied camera culling and deterministic level-of-detail;
    /// the shell mounts only what this model contains.
    fn viewport(&self, nav: Option<&str>) -> Option<ViewportModel>;

    /// Canvas input routed back to the owning module. The outcome separates
    /// camera-only redraws from mutations that can reorder or re-key rows.
    fn viewport_input(&mut self, nav: Option<&str>, input: ViewportInput) -> ViewportInputOutcome;
}

/// Migration worker lifecycle handoff.
pub trait ImportHandoffPort {
    /// A migration worker atomically claimed its actual run id. `requested`
    /// is the stale candidate the wizard originally staged; `job` is the
    /// actual job now holding the run claim.
    fn import_started(&mut self, requested: &str, job: &ImportJob) -> Vec<Intent>;

    /// A migration worker ended. `job` carries the operation's stable identity
    /// in its cancellation token; implementations correlate that token before
    /// applying completion state.
    fn import_finished(&mut self, job: &ImportJob) -> Vec<Intent>;
}

/// Decoded migration-lab link-audit evidence consumed by Audit.
pub trait LinkAuditEvidencePort {
    fn merge_link_audit(
        &mut self,
        run_id: &str,
        findings: &[crate::modules::audit::LinkAuditEvidence],
    );
}

/// Decoded boris-content-audit run evidence consumed by Audit.
pub trait ContentAuditEvidencePort {
    fn merge_content_audit(&mut self, evidence: crate::modules::audit::ContentAuditEvidence);

    /// A workspace content-audit worker atomically claimed its run id.
    fn content_audit_started(&mut self, _requested: &str, _job: &ContentAuditJob) {}

    /// A workspace content-audit worker reached a terminal state, including
    /// refusal or failure before report evidence existed.
    fn content_audit_finished(
        &mut self,
        _job: &ContentAuditJob,
        _summary: &cv_core::events::shell::ContentAuditRunSummary,
    ) {
    }
}

/// Cross-module row references: revealability, click-through targets, and
/// editable sources. `None` is a row-level answer inside a lane that exposes
/// this port; lanes without the port are not reference participants at all.
pub trait RowReferencePort {
    /// Whether `key` names a row this module can reveal.
    fn contains(&self, key: &str) -> bool;

    /// Click-through target for a row, if it names a noun elsewhere.
    fn link(&self, key: &str) -> Option<Link>;

    /// The page source a row edits, relative to the content input; its
    /// companion is then the editor. `None`: a reading companion.
    fn source(&self, key: &str) -> Option<String>;
}

/// Boris entity IDs that the selected reading sketch may link to.
pub trait ReadingLinkPort {
    fn reading_links(&self, key: &str) -> std::collections::BTreeMap<String, Link>;
}

/// Count shown on the module's rail entry (for example, open findings).
pub trait RailBadgePort {
    fn badge(&self) -> Option<u64>;
}
