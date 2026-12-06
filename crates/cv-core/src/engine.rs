//! Engine port — capability-honest, synchronous. `cv-engine` is the only
//! `std::process::Command` owner; consumers see this trait and fixtures
//! (`StubEngine`) only.

use crate::events::{Envelope, EventId};
use crate::sys::{Hash, Timestamp};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Defines every derivable spelling of the Boris release pin from one
/// release literal and one revision literal. Boris product versions are
/// provenance and recency only; compatibility lives in schema-bearing
/// contracts.
macro_rules! define_boris_pin {
    ($release:literal, $vcs:literal, $zig_series:literal) => {
        /// Boris calendar release capture-vector is pinned to, without the
        /// `boris/` product prefix.
        pub const BORIS_RELEASE: &str = $release;
        /// Full `--version` product id of the pinned engine.
        pub const BORIS_VERSION: &str = concat!("boris/", $release);
        /// Upstream git tag for the pinned engine release.
        pub const BORIS_TAG: &str = concat!("v", $release);
        /// Git revision the pinned tag resolves to. Short revisions must stay
        /// at least seven characters because the spawn gate treats them as
        /// unambiguous prefixes.
        pub const BORIS_VCS_REVISION: &str = $vcs;
        /// Zig compiler series required to build the pinned Boris tag.
        pub const BORIS_ZIG_SERIES: &str = $zig_series;
    };
}

define_boris_pin!("2026.12.0", "ebe3ddc", "0.17.");

/// The one Boris engine build Capture Vector accepts. The exact pin is
/// provenance; schema versions carry compatibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BorisPin {
    pub version: &'static str,
    pub vcs_revision: &'static str,
    pub zig_series: &'static str,
}

/// The canonical engine pin mirrored by `fixtures/MANIFEST.toml`.
pub const BORIS_PIN: BorisPin = BorisPin {
    version: BORIS_VERSION,
    vcs_revision: BORIS_VCS_REVISION,
    zig_series: BORIS_ZIG_SERIES,
};

/// Event sink — the channel-sink port shape. Implementations deliver
/// envelopes; the rune side wakes and drains, never blocks.
pub type EventSink = Box<dyn FnMut(Envelope) + Send>;

/// Cooperative cancellation shared by a shell operation and the engine
/// worker carrying it out. Equality is token identity, not momentary state.
#[derive(Clone, Default, Debug)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

impl PartialEq for CancelToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for CancelToken {}

/// What this engine can do **on this OS** — probed at startup, surfaced
/// in Doctor. Platform gaps are honest, never hidden.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct EngineCaps {
    pub watch: bool,
    pub serve: bool,
    pub authoring: bool,
    pub writes: bool,
}

/// Redacted output of the offline Nostr signer. stdout/stderr have already
/// been scrubbed against the key encoding forms by the engine boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NostrSignOutput {
    pub exit: ExitClass,
    pub stdout: String,
    pub stderr: String,
}

/// Exit code classes: Boris exit `0/1/2/3` maps verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExitClass {
    Ok,
    ContentFailure,
    UsageError,
    IoFailure,
}

impl ExitClass {
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Ok,
            1 => Self::ContentFailure,
            2 => Self::UsageError,
            _ => Self::IoFailure,
        }
    }
}

/// Engine identity as recorded in the ledger: `boris --version` gate +
/// `--build-info` output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineInfo {
    pub version: String,
    pub vcs_revision: Option<String>,
    pub caps: EngineCaps,
}

/// A Boris verb. Mutating verbs serialize per workspace; reads
/// parallelize (see `EngineScheduler`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verb {
    Build,
    Validate,
    Check,
    Plan,
    Graph,
    /// `boris impact <id>`: the read-only transitive impact of one page,
    /// named by its graph id.
    Impact {
        id: String,
    },
    Export {
        kind: ExportKind,
    },
    /// Boris IR mode (`graph.json`, `completion.json`, …) into a
    /// workspace-relative directory of its own, so it can run beside a
    /// live watch. `input` is the content root the watch was given.
    Ir {
        out: String,
        input: Option<String>,
    },
    Publish {
        target: String,
    },
    /// `boris init <dir> --type <archetype>`: write a starter site into
    /// `dir`, which Boris requires to be empty or absent.
    Init {
        dir: String,
        archetype: String,
    },
    Custom {
        name: String,
        args: Vec<String>,
    },
}

impl Verb {
    /// The verb's name as `EngineEvent::VerbFinished` reports it — one
    /// spelling for every `Engine` implementation.
    pub fn name(&self) -> String {
        match self {
            Self::Build => "build".into(),
            Self::Validate => "validate".into(),
            Self::Check => "check".into(),
            Self::Plan => "plan".into(),
            Self::Graph => "graph".into(),
            Self::Impact { .. } => "impact".into(),
            Self::Export { kind } => format!("export:{kind:?}").to_lowercase(),
            Self::Ir { .. } => "ir".into(),
            Self::Publish { target } => format!("publish:{target}"),
            Self::Init { .. } => "init".into(),
            Self::Custom { name, .. } => name.clone(),
        }
    }

    /// Does this verb write into the workspace? Mutating verbs are
    /// serialized; reads parallelize (see `EngineScheduler`). Unknown
    /// (`Custom`) verbs are assumed mutating — serializing a read is safe,
    /// the reverse is not.
    pub fn is_mutating(&self) -> bool {
        !matches!(
            self,
            Self::Validate | Self::Check | Self::Plan | Self::Graph | Self::Impact { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportKind {
    Out,
    Rag,
    Context,
    Llms,
    Rss,
    Sitemap,
}

/// Fingerprint stolen from boris-editor: SHA-256 + mtime, staged
/// `*.tmp` + atomic rename (the watcher treats a rename as one clean
/// change; Windows retries on sharing violation).
///
/// Windows retry pin: on `ERROR_SHARING_VIOLATION`/`ERROR_ACCESS_DENIED`
/// from the rename, retry up to 8 times on a linear 25 ms backoff
/// (`cv-engine`'s `SHARING_RETRIES`/`SHARING_BACKOFF`; AV filters and
/// reader handles release quickly). Exhaustion fails the
/// write as an honest diagnostic — saves never silently drop, and the
/// retry loop never runs on the UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    pub sha256: Hash,
    pub mtime: Timestamp,
}

/// Draft content handed to `write_content`. The writer does **not**
/// validate frontmatter — `boris validate` judges.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageDraft {
    /// Repo-relative destination (a path is a write target, not an id).
    pub path: String,
    pub body: String,
    /// Expected fingerprint of the file being replaced — saves are
    /// fingerprinted, so a file changed under us fails honestly.
    pub base: Option<Fingerprint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WriteOutcome {
    Written {
        fingerprint: Fingerprint,
    },
    /// Base fingerprint didn't match disk — the file moved under us.
    StaleBase {
        found: Fingerprint,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoveOutcome {
    Removed,
    /// Base fingerprint didn't match disk; nothing was removed.
    StaleBase {
        found: Fingerprint,
    },
}

/// A content move whose destination carries `body`. The body is usually
/// the source verbatim; page lifecycle uses the same operation when it
/// must pin an explicit `id:` before moving a path-derived id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageMove {
    /// Workspace-relative source and destination.
    pub from: String,
    pub to: String,
    pub body: String,
    /// Required fingerprint of `from`; `to` must not exist.
    pub base: Fingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MoveOutcome {
    Moved {
        fingerprint: Fingerprint,
    },
    /// `from` no longer matches the fingerprint the caller read.
    SourceStale {
        found: Fingerprint,
    },
    /// `to` already exists; overwrite is never implicit.
    TargetExists {
        found: Fingerprint,
    },
}

/// Handle to a live watch session. `stop()` kills child + process group.
pub trait WatchHandle: Send {
    fn session(&self) -> &crate::events::SessionId;
    fn stop(&mut self);
}

/// The engine port. Synchronous signatures by design — `cv-engine`
/// adapts subprocess IO onto threads and feeds `EventSink`; callers stay
/// sync.
pub trait Engine: Send {
    fn locate(&self) -> crate::Result<EngineInfo>;
    fn capabilities(&self) -> EngineCaps;
    /// Disk-truth resync — re-read `.boris/` + last reports. Called on
    /// watch session change or cursor desync.
    fn snapshot(&self) -> crate::Result<crate::rules::ArtifactSet>;
    fn watch(&self, sink: EventSink) -> crate::Result<Box<dyn WatchHandle>>;
    fn run(&self, cmd: &Verb, sink: EventSink) -> crate::Result<ExitClass>;

    /// `run` with an explicit causal link to the event that prompted it.
    /// Implementations that emit one-shot envelopes must mint that link
    /// into them so replay observes the same causality as live delivery.
    fn run_caused(
        &self,
        cmd: &Verb,
        sink: EventSink,
        cause: Option<&EventId>,
    ) -> crate::Result<ExitClass>;
    /// A user-requested run whose outcome is the evidence itself: the
    /// terminal envelope is `EngineEvent::VerbReported` (argv, exit code,
    /// duration, output) instead of `VerbFinished`, and `cancel` stops the
    /// child. Engines without reporting support refuse rather than
    /// emitting the wrong terminal event.
    fn run_reported(
        &self,
        cmd: &Verb,
        sink: EventSink,
        cancel: &CancelToken,
    ) -> crate::Result<ExitClass> {
        let _ = (cmd, sink, cancel);
        Err(crate::Error::Engine(
            "engine does not support reported verb runs".into(),
        ))
    }

    /// Run the read-only native Nostr planner and return its full stdout
    /// out-of-band. Unlike `run_reported`, this artifact channel is not
    /// bounded by the event journal's stdout cap: the unsigned plan embeds
    /// article bodies and byte truncation would corrupt the sealed input.
    fn plan_nostr(&self, profile: &str, cancel: &CancelToken) -> crate::Result<NostrSignOutput> {
        let _ = (profile, cancel);
        Err(crate::Error::Engine(
            "engine does not support native Nostr planning".into(),
        ))
    }

    /// Sign one Nostr plan artifact offline, with key material supplied
    /// only for this call. Implementations must feed it to `boris nostr
    /// sign --key-stdin` on stdin and must never place it in argv, env,
    /// logs, events, or persistent state. Paths are workspace-relative
    /// artifact paths owned by the publish lane. Engines without the
    /// stdin-secret channel refuse honestly.
    /// Whether the implementation exposes the stdin-secret Nostr signer.
    /// This is capability metadata only and never touches key material.
    fn supports_nostr_signing(&self) -> bool {
        false
    }

    fn sign_nostr(
        &self,
        plan: &Path,
        out: &Path,
        key: &[u8],
        cancel: &CancelToken,
    ) -> crate::Result<NostrSignOutput> {
        let _ = (plan, out, key, cancel);
        Err(crate::Error::Engine(
            "engine does not support stdin-secret Nostr signing".into(),
        ))
    }
    fn write_content(
        &self,
        draft: &PageDraft,
        base: Option<Fingerprint>,
    ) -> crate::Result<WriteOutcome>;
    /// Fingerprint-checked delete. Default is honest refusal for engines
    /// without a content-write capability.
    fn remove_content(&self, path: &str, _base: Fingerprint) -> crate::Result<RemoveOutcome> {
        Err(crate::Error::Engine(format!(
            "engine does not support removing {path}"
        )))
    }
    /// Fingerprint-checked move/write. The implementation performs the
    /// destination write and source removal as one serialized mutation.
    fn move_content(&self, mv: &PageMove) -> crate::Result<MoveOutcome> {
        let _ = mv;
        Err(crate::Error::Engine(
            "engine does not support moving content".into(),
        ))
    }
}

/// Where the engine binary came from (Doctor disclosure).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineSource {
    /// `CV_BORIS_BIN` env override.
    EnvOverride,
    /// Bundled with the app — the pinned one in `MANIFEST.toml`.
    Bundled,
    Path,
    SiblingCheckout,
}

pub use crate::events::Cursor as EngineCursor;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_map_verbatim() {
        assert_eq!(ExitClass::from_code(0), ExitClass::Ok);
        assert_eq!(ExitClass::from_code(1), ExitClass::ContentFailure);
        assert_eq!(ExitClass::from_code(2), ExitClass::UsageError);
        assert_eq!(ExitClass::from_code(3), ExitClass::IoFailure);
        assert_eq!(ExitClass::from_code(137), ExitClass::IoFailure);
    }

    #[test]
    fn a_reported_stdout_is_cut_under_the_cap_on_a_char_boundary() {
        use crate::events::engine::VerbReport;
        let small = "graph TD\n";
        assert_eq!(VerbReport::bounded_stdout(small), small);
        let big = "é".repeat(VerbReport::STDOUT_CAP);
        let cut = VerbReport::bounded_stdout(&big);
        assert!(cut.len() < big.len());
        assert!(cut.ends_with(&format!(
            "… {} more bytes not kept",
            big.len() - VerbReport::STDOUT_CAP
        )));
    }
}
