//! Doctor — one place that says which engine this window runs, how it
//! was found, what the capability probe saw on this OS, how the watch
//! session is doing, and the state of the `.cv/` sidecar. Off the rail:
//! the `shell.doctor` command and the status bar's engine chip open it.
//!
//! Two inputs: [`Facts`] the composition root fills through a [`Feed`]
//! (engine lookup, probe, store, app build), and the committed event
//! stream, which [`WatchLog`] folds into the watch session's state. The
//! support bundle ([`bundle`]) is built from the same two.

pub mod bundle;
pub mod facts;
mod sections;
use sections::store_items;
#[cfg(test)]
mod tests;

pub use facts::{
    AppBuild, ContentAudit, ContentAuditHealth, ContentAuditLatestRun, ContentAuditReportState,
    ContentAuditRunLifecycle, ContentAuditState, EngineState, Facts, Feed, ImportsHealth, Lab,
    Located, Lock, LockHolder, Namespace, Pin, Probe, Stamp, Store,
};

use crate::command::{CommandSpec, Intent};
use crate::module::{ActivationPort, CommandPort, EventIngestPort, RowReferencePort};
use crate::module::{
    Chip, InspectorModel, Link, Module, ModuleRegistration, ModuleSpec, NavItem, NavModel,
    ReadingLine, ReadingModel, Registry, RowModel, Slot, Tone,
};
use crate::modules::migrate::LabState;
use cv_core::diagnostic::{Diagnostic, Severity};
use cv_core::engine::{BORIS_TAG, BORIS_VERSION, EngineSource, ExitClass};
use cv_core::events::engine::{BuildPhase, EngineEvent, WatchEndReason, WatchExit};
use cv_core::events::shell::{DegradedReason, ShellEvent};
use cv_core::events::{AppEvent, Cursor, Envelope, EventId};
use std::cell::RefCell;

pub const ID: &str = "doctor";
pub const COPY_BUNDLE: &str = "doctor.copy-bundle";
pub const REBUILD_INDEX: &str = "doctor.rebuild-index";

thread_local! {
    static FEED: RefCell<Option<Feed>> = const { RefCell::new(None) };
}

/// Composition-root hook: Doctor modules registered on this thread from
/// now on read `feed`.
pub fn install(feed: Feed) {
    FEED.with(|f| *f.borrow_mut() = Some(feed));
}

/// The feed the next `register` on this thread uses (installing an empty
/// one when none was).
pub fn installed() -> Feed {
    FEED.with(|f| f.borrow_mut().get_or_insert_with(Feed::default).clone())
}

pub fn register(r: &mut Registry) {
    r.register(
        ModuleRegistration::new(DoctorModule::new(installed()))
            .with_event_ingest()
            .with_activation()
            .with_commands()
            .with_row_references()
            .build(),
    )
    .expect("doctor module id is unique");
}

/// The last non-recoverable build failure and what it reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Fatal {
    pub phase: BuildPhase,
    pub diagnostics: Vec<Diagnostic>,
    /// The failure itself carried none; these came from the diagnostic
    /// one-shot build in this fatal session's recovery window.
    pub from_followup: bool,
    session: String,
    seq: u64,
    event: EventId,
    followup_armed: bool,
}

/// A one-shot build outcome waiting for the `VerbFinished` envelope that
/// identifies whether it was the recovery `build` or another verb such as `ir`.
#[derive(Debug, Clone, PartialEq)]
struct Followup {
    diagnostics: Vec<Diagnostic>,
}

/// The watch session as the committed event stream tells it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WatchLog {
    pub session: Option<String>,
    pub schema: Option<u32>,
    pub compiler: Option<String>,
    /// Cursor of the newest engine envelope.
    pub last_cursor: Option<Cursor>,
    pub engine_events: u64,
    pub ended: Option<WatchEndReason>,
    pub watch_exit: Option<WatchExit>,
    pub last_verb: Option<(String, ExitClass)>,
    pub fatal: Option<Fatal>,
    followup: Option<Followup>,
    /// A watch-dead disclosure arrived after the newest session start.
    pub dead: bool,
    pub degraded: Option<DegradedReason>,
}

impl WatchLog {
    pub fn ingest(&mut self, env: &Envelope) -> bool {
        match &env.payload {
            AppEvent::Engine(ev) => {
                self.last_cursor = Some(env.cursor.clone());
                self.engine_events += 1;
                match ev {
                    EngineEvent::WatchSessionStarted { schema, compiler } => {
                        self.session = Some(env.cursor.session.0.clone());
                        self.schema = Some(*schema);
                        self.compiler = Some(compiler.clone());
                        self.ended = None;
                        self.watch_exit = None;
                        self.dead = false;
                        if let Some(f) = &mut self.fatal {
                            f.followup_armed = false;
                        }
                        self.followup = None;
                    }
                    EngineEvent::WatchSessionEnded { reason, exit } => {
                        self.ended = Some(reason.clone());
                        self.watch_exit = *exit;
                        if let Some(f) = &mut self.fatal
                            && f.session == env.cursor.session.0
                            && f.seq < env.cursor.seq
                            && f.diagnostics.is_empty()
                            && !f.from_followup
                        {
                            // A native fatal watch has now ended. Only
                            // envelopes explicitly caused by this fatal event
                            // may complete the diagnostic recovery attempt.
                            f.followup_armed = true;
                        }
                    }
                    EngineEvent::VerbFinished { verb, exit } => {
                        self.last_verb = Some((verb.clone(), *exit));
                        self.close_followup(verb, env);
                    }
                    EngineEvent::VerbFailed { verb, .. } => self.close_followup(verb, env),
                    EngineEvent::BuildFinished { diagnostics, .. } => {
                        if self.followup_open(env) {
                            self.followup = Some(Followup {
                                diagnostics: diagnostics.clone(),
                            });
                        }
                    }
                    EngineEvent::BuildFailed {
                        phase,
                        diagnostics,
                        recoverable,
                    } => {
                        if self.followup_open(env) {
                            self.followup = Some(Followup {
                                diagnostics: diagnostics.clone(),
                            });
                        } else if !recoverable {
                            self.fatal = Some(Fatal {
                                phase: *phase,
                                diagnostics: diagnostics.clone(),
                                from_followup: false,
                                session: env.cursor.session.0.clone(),
                                seq: env.cursor.seq,
                                event: env.event_id.clone(),
                                followup_armed: false,
                            });
                        }
                    }
                    _ => {}
                }
                true
            }
            AppEvent::Shell(ShellEvent::Degraded { reason }) => {
                if matches!(
                    reason,
                    DegradedReason::WatchDead | DegradedReason::EngineBuildFailing
                ) {
                    self.dead = true;
                }
                self.degraded = Some(reason.clone());
                true
            }
            _ => false,
        }
    }

    /// Recovery candidates must carry an explicit causal link back to
    /// the fatal envelope. Same-session order alone is not evidence: IR
    /// projections and publish preflight builds share the watch cursor
    /// session and can complete in this window.
    fn followup_open(&self, env: &Envelope) -> bool {
        self.fatal.as_ref().is_some_and(|f| {
            f.followup_armed
                && f.session == env.cursor.session.0
                && f.seq < env.cursor.seq
                && f.diagnostics.is_empty()
                && !f.from_followup
                && env.cause.as_ref() == Some(&f.event)
        })
    }

    /// Pair the caused one-shot build outcome with its completing verb.
    /// Uncaused `build`, `ir`, publish-preflight, or other same-session
    /// verb events neither supply diagnostics nor close the recovery window.
    fn close_followup(&mut self, verb: &str, env: &Envelope) {
        if verb != "build" || env.cause.is_none() {
            return;
        }
        let caused = self
            .fatal
            .as_ref()
            .is_some_and(|f| env.cause.as_ref() == Some(&f.event));
        if !caused {
            return;
        }
        let followup = self.followup.take();
        if let Some(f) = &mut self.fatal {
            if let Some(followup) = followup
                && !followup.diagnostics.is_empty()
            {
                f.diagnostics = followup.diagnostics;
                f.from_followup = true;
            }
            f.followup_armed = false;
        }
    }

    pub fn live(&self) -> bool {
        self.session.is_some() && self.ended.is_none() && !self.dead
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Engine,
    Lab,
    ContentAudit,
    Probe,
    Watch,
    Store,
    App,
}

const SECTIONS: [(Section, &str, &str); 7] = [
    (Section::Engine, "engine", "Engine"),
    (Section::Lab, "lab", "Migration lab"),
    (Section::ContentAudit, "content-audit", "Content audit"),
    (Section::Probe, "probe", "Capabilities"),
    (Section::Watch, "watch", "Watch session"),
    (Section::Store, "store", ".cv/ store"),
    (Section::App, "app", "App build"),
];

fn section(nav: Option<&str>) -> Section {
    SECTIONS
        .iter()
        .find(|(_, k, _)| Some(*k) == nav)
        .map_or(Section::Engine, |(s, _, _)| *s)
}

/// One fact: a row in its section and a reading pane of detail.
#[derive(Debug, Clone, Default)]
struct Item {
    key: String,
    label: String,
    value: String,
    tone: Tone,
    badge: Option<Chip>,
    /// `value` is a path: the row shows it as the title, cut from the start.
    path: bool,
    lines: Vec<ReadingLine>,
    diagnostics: Vec<Diagnostic>,
}

impl Item {
    fn new(key: impl Into<String>, label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value: value.into(),
            ..Self::default()
        }
    }
    fn tone(mut self, t: Tone) -> Self {
        self.tone = t;
        self
    }
    fn badge(mut self, text: &str, t: Tone) -> Self {
        self.badge = Some(Chip::new(text, t));
        self
    }
    fn path(mut self) -> Self {
        self.path = true;
        self
    }
    fn say(mut self, text: impl Into<String>) -> Self {
        self.lines.push(note(text));
        self
    }
    fn line(mut self, label: &str, text: impl Into<String>) -> Self {
        self.lines.push(ReadingLine {
            label: Some(label.into()),
            text: text.into(),
            tone: Tone::Normal,
            mono: true,
        });
        self
    }
    fn problem(&self) -> bool {
        let bad = |t: Tone| matches!(t, Tone::Warn | Tone::Error);
        bad(self.tone) || self.badge.as_ref().is_some_and(|c| bad(c.tone))
    }
    fn severity(&self) -> Tone {
        let badge = self.badge.as_ref().map_or(Tone::Normal, |c| c.tone);
        if self.tone == Tone::Error || badge == Tone::Error {
            Tone::Error
        } else {
            Tone::Warn
        }
    }
}

fn note(text: impl Into<String>) -> ReadingLine {
    ReadingLine {
        text: text.into(),
        tone: Tone::Dim,
        ..ReadingLine::default()
    }
}

pub fn source_label(s: &EngineSource) -> &'static str {
    match s {
        EngineSource::EnvOverride => "CV_BORIS_BIN",
        EngineSource::Bundled => "bundled",
        EngineSource::Path => "PATH",
        EngineSource::SiblingCheckout => "sibling checkout",
    }
}

fn source_text(s: &EngineSource) -> &'static str {
    match s {
        EngineSource::EnvOverride => "the CV_BORIS_BIN override",
        EngineSource::Bundled => "the engines/ directory bundled with the app",
        EngineSource::Path => "the first boris on PATH",
        EngineSource::SiblingCheckout => "a sibling boris checkout (CV_BORIS_SIBLING=1)",
    }
}

/// Whether the engine this window runs is the pinned one: `None` when no
/// gate has run yet.
pub fn pin_matches(f: &Facts) -> Option<bool> {
    match &f.engine {
        EngineState::Located(_) => Some(true),
        EngineState::Fixture { version, .. } => Some(*version == f.pin.version),
        EngineState::VersionMismatch { .. } | EngineState::BuildInfoInvalid { .. } => Some(false),
        _ => None,
    }
}

/// Same meaning as [`source_label`], for the migration lab's override.
pub fn lab_source_label(s: &EngineSource) -> &'static str {
    match s {
        EngineSource::EnvOverride => "CV_MIGRATION_LAB_BIN",
        EngineSource::Bundled => "bundled",
        EngineSource::Path => "PATH",
        EngineSource::SiblingCheckout => "sibling checkout",
    }
}

pub(crate) fn lab_path(state: &LabState) -> Option<&str> {
    match state {
        LabState::Located { path, .. }
        | LabState::OverrideMissing { path }
        | LabState::Mismatch { path, .. } => Some(path),
        _ => None,
    }
}

/// Whether the migration lab this window runs is the pinned one: `None`
/// when no gate has run yet.
pub fn lab_pin_matches(f: &Facts) -> Option<bool> {
    match &f.lab.state {
        LabState::Located { tool_id, .. } => Some(*tool_id == f.lab.pin.version),
        LabState::Mismatch { .. } => Some(false),
        _ => None,
    }
}

fn fix_absent() -> String {
    format!(
        "Put {BORIS_VERSION} on PATH or set CV_BORIS_BIN to it, then reopen the \
         workspace. The workspace stays browsable from disk meanwhile."
    )
}

fn fix_mismatch() -> String {
    format!(
        "Build the pinned tag ({BORIS_TAG}) or point CV_BORIS_BIN at it, then \
         reopen the workspace. The pin is deliberate: the contract mirrors are keyed to it."
    )
}

fn engine_items(f: &Facts) -> Vec<Item> {
    let pin = format!("{} @ {}", f.pin.version, f.pin.vcs_revision);
    let status = match &f.engine {
        EngineState::NotStarted => Item::new("engine.status", "Not located yet", "no workspace")
            .tone(Tone::Dim)
            .badge("idle", Tone::Dim)
            .say("No workspace is open, so nothing has looked for Boris. Open one with Open workspace… (mod+shift+O) or launch with --project <dir>."),
        EngineState::Locating => Item::new("engine.status", "Locating Boris…", "gate and probe running")
            .tone(Tone::Dim)
            .badge("locating", Tone::Dim)
            .say("The boot thread runs --version and --build-info against the pin, then the capability probe."),
        EngineState::Fixture { corpus, version, .. } => {
            Item::new("engine.status", version.clone(), "fixture replay")
                .badge("fixture", Tone::Dim)
                .say(format!("The fixture demo replays fixtures/captures/{corpus}; no engine binary runs. Open a workspace to run a real engine."))
        }
        EngineState::Located(l) => Item::new("engine.status", l.version.clone(), source_label(&l.source))
            .tone(Tone::Ok)
            .badge("OK", Tone::Ok)
            .line("binary", l.path.clone())
            .line("pin", pin.clone())
            .say("The binary passed the --version and --build-info gate against the pin."),
        EngineState::NotFound => Item::new(
            "engine.status",
            "Boris not found",
            format!("{} searched", f.candidates.len()),
        )
        .tone(Tone::Error)
        .badge("absent", Tone::Error)
        .say(fix_absent()),
        EngineState::OverrideMissing { path } => {
            Item::new("engine.status", "CV_BORIS_BIN is not an executable", path.clone())
                .tone(Tone::Error)
                .badge("absent", Tone::Error)
                .say("An explicit override never falls through to another engine: fix or unset CV_BORIS_BIN, then reopen the workspace.")
        }
        EngineState::VersionMismatch { source, path, found, found_vcs } => Item::new(
            "engine.status",
            found.clone(),
            source_label(source),
        )
        .tone(Tone::Warn)
        .badge("mismatch", Tone::Warn)
        .line("found", format!("{found} @ {}", found_vcs.as_deref().unwrap_or("no revision")))
        .line("want", pin.clone())
        .line("binary", path.clone())
        .say(fix_mismatch()),
        EngineState::BuildInfoInvalid { path, .. } => {
            Item::new("engine.status", "Invalid --build-info", "not a Boris record")
                .tone(Tone::Warn)
                .badge("mismatch", Tone::Warn)
                .line("want", pin.clone())
                .line("binary", path.clone())
                .say(fix_mismatch())
        }
        EngineState::Failed { error } => Item::new("engine.status", "Engine gate failed", error.clone())
            .tone(Tone::Error)
            .badge("failed", Tone::Error)
            .line("error", error.clone()),
    };
    let mut out = vec![status];
    if let Some(p) = f.engine.path() {
        out.push(Item::new("engine.path", "Binary", p).path());
    }
    if let Some(s) = f.engine.source() {
        out.push(
            Item::new("engine.source", "Located via", source_label(s))
                .say(format!("Found through {}.", source_text(s)))
                .say("Search order: CV_BORIS_BIN, then the app's bundled engines/, then PATH, then a sibling checkout (only with CV_BORIS_SIBLING=1). The first that exists is gated; a mismatch never falls through to the next."),
        );
    }
    match &f.engine {
        EngineState::Located(l) => {
            out.push(Item::new("engine.version", "--version", l.version.clone()));
            let mut bi = Item::new("engine.build-info", "--build-info", l.vcs_revision.clone());
            bi.lines.push(ReadingLine {
                label: Some("stdout".into()),
                text: l.build_info_raw.clone(),
                tone: Tone::Normal,
                mono: true,
            });
            out.push(bi);
        }
        EngineState::VersionMismatch {
            found, found_vcs, ..
        } => {
            out.push(Item::new("engine.version", "--version", found.clone()).tone(Tone::Warn));
            out.push(Item::new(
                "engine.build-info",
                "--build-info",
                found_vcs.clone().unwrap_or_else(|| "no revision".into()),
            ));
        }
        EngineState::BuildInfoInvalid { raw, .. } => {
            out.push(
                Item::new("engine.build-info", "--build-info", "not a Boris record")
                    .tone(Tone::Warn)
                    .line("stdout", raw.clone()),
            );
        }
        EngineState::Fixture {
            version,
            vcs_revision,
            ..
        } => {
            out.push(Item::new(
                "engine.version",
                "Captured compiler",
                version.clone(),
            ));
            if let Some(v) = vcs_revision {
                out.push(Item::new(
                    "engine.build-info",
                    "Captured revision",
                    v.clone(),
                ));
            }
        }
        _ => {}
    }
    let mut pin_item = Item::new("engine.pin", "Pin", f.pin.version.clone())
        .line("revision", f.pin.vcs_revision.clone())
        .say("The one engine this build accepts, as fixtures/MANIFEST.toml records it.");
    pin_item = match pin_matches(f) {
        Some(true) => pin_item.badge("match", Tone::Ok),
        Some(false) => pin_item.badge("differs", Tone::Warn),
        None => pin_item.badge("unchecked", Tone::Dim),
    };
    out.push(pin_item);
    let mut search = Item::new(
        "engine.search",
        "Search order",
        match f.candidates.len() {
            0 => "not searched".to_string(),
            1 => "1 candidate".to_string(),
            n => format!("{n} candidates"),
        },
    );
    let used = f.engine.path();
    for (src, p) in &f.candidates {
        let hit = used == Some(p.as_str());
        search.lines.push(ReadingLine {
            label: Some(if hit { "used" } else { source_label(src) }.into()),
            text: p.clone(),
            tone: if hit { Tone::Ok } else { Tone::Dim },
            mono: true,
        });
    }
    out.push(search);
    out
}

const FIX_LAB: &str = "Build the pinned boris-migration-lab (scripts/fetch-migration-lab.sh) and put it on PATH or point CV_MIGRATION_LAB_BIN at it, then reopen the workspace. Runs already under .cv/imports/ stay readable without it.";

fn lab_items(f: &Facts) -> Vec<Item> {
    let pin = format!("{} @ {}", f.lab.pin.version, f.lab.pin.vcs_revision);
    let state = &f.lab.state;
    let status = match state {
        LabState::NoWorkspace => Item::new("lab.status", "Not located yet", "no workspace")
            .tone(Tone::Dim)
            .badge("idle", Tone::Dim)
            .say("No workspace is open, so nothing has looked for boris-migration-lab. Open one with Open workspace… (mod+shift+O) or launch with --project <dir>."),
        LabState::Fixture { tool_id } => Item::new("lab.status", tool_id.clone(), "fixture replay")
            .badge("fixture", Tone::Dim)
            .say("The fixture demo replays checked-in migration captures; no lab binary runs. Open a workspace to run a real lab."),
        LabState::Located {
            tool_id,
            source,
            path,
        } => Item::new("lab.status", tool_id.clone(), source.clone())
            .tone(Tone::Ok)
            .badge("OK", Tone::Ok)
            .line("binary", path.clone())
            .line("pin", pin.clone())
            .say("The binary passed the --version gate against the migration-lab pin."),
        LabState::Absent { searched } => Item::new(
            "lab.status",
            "boris-migration-lab not found",
            format!("{} searched", searched.len()),
        )
        .tone(Tone::Error)
        .badge("absent", Tone::Error)
        .say(FIX_LAB),
        LabState::OverrideMissing { path } => {
            Item::new("lab.status", "CV_MIGRATION_LAB_BIN is not an executable", path.clone())
                .tone(Tone::Error)
                .badge("absent", Tone::Error)
                .say("An explicit override never falls through to another lab binary: fix or unset CV_MIGRATION_LAB_BIN, then reopen the workspace.")
        }
        LabState::Mismatch {
            found,
            want,
            path,
            source,
        } => Item::new("lab.status", found.clone(), format!("pinned {want}"))
            .tone(Tone::Warn)
            .badge("mismatch", Tone::Warn)
            .line("found", found.clone())
            .line("want", pin.clone())
            .line("located via", source.clone())
            .line("binary", path.clone())
            .say(FIX_LAB),
        LabState::Failed { error } => Item::new("lab.status", "Lab gate failed", error.clone())
            .tone(Tone::Error)
            .badge("failed", Tone::Error)
            .line("error", error.clone())
            .say(FIX_LAB),
    };
    let mut out = vec![status];
    if let Some(p) = lab_path(state) {
        out.push(Item::new("lab.path", "Binary", p).path());
    }
    match state {
        LabState::Located { source, .. } | LabState::Mismatch { source, .. } => {
            out.push(
                Item::new("lab.source", "Located via", source.clone())
                    .say(format!("Found through {source}."))
                    .say("Search order: CV_MIGRATION_LAB_BIN, then the app's bundled engines/, then PATH, then a sibling checkout (only with CV_MIGRATION_LAB_SIBLING=1). The first that exists is gated; a mismatch never falls through to the next."),
            );
        }
        LabState::OverrideMissing { .. } => {
            out.push(
                Item::new("lab.source", "Located via", "CV_MIGRATION_LAB_BIN").say(
                    "An explicit override is the only candidate tried; it never falls through.",
                ),
            );
        }
        _ => {}
    }
    match state {
        LabState::Located { tool_id, .. } => {
            out.push(Item::new("lab.version", "--version", tool_id.clone()));
        }
        LabState::Mismatch { found, .. } => {
            out.push(Item::new("lab.version", "--version", found.clone()).tone(Tone::Warn));
        }
        LabState::Fixture { tool_id } => {
            out.push(Item::new("lab.version", "Captured tool", tool_id.clone()));
        }
        _ => {}
    }
    let mut pin_item = Item::new("lab.pin", "Pin", f.lab.pin.version.clone())
        .line("revision", f.lab.pin.vcs_revision.clone())
        .say("The one migration lab this build accepts. The lab reports only a tool id, not the source commit; the pin's commit is release evidence.");
    pin_item = match lab_pin_matches(f) {
        Some(true) => pin_item.badge("match", Tone::Ok),
        Some(false) => pin_item.badge("differs", Tone::Warn),
        None => pin_item.badge("unchecked", Tone::Dim),
    };
    out.push(pin_item);

    let mut candidates = f.lab.candidates.clone();
    if candidates.is_empty()
        && let LabState::Absent { searched } = state
    {
        candidates = searched
            .iter()
            .map(|p| (EngineSource::Path, p.clone()))
            .collect();
    }
    let mut search = Item::new(
        "lab.search",
        "Search order",
        match candidates.len() {
            0 => "not searched".to_string(),
            1 => "1 candidate".to_string(),
            n => format!("{n} candidates"),
        },
    );
    let used = lab_path(state);
    for (src, p) in &candidates {
        let hit = used == Some(p.as_str());
        search.lines.push(ReadingLine {
            label: Some(if hit { "used" } else { lab_source_label(src) }.into()),
            text: p.clone(),
            tone: if hit { Tone::Ok } else { Tone::Dim },
            mono: true,
        });
    }
    out.push(search);
    out
}

/// Same meaning as [`lab_source_label`], for the content-audit override.
pub fn content_audit_source_label(s: &EngineSource) -> &'static str {
    match s {
        EngineSource::EnvOverride => "CV_CONTENT_AUDIT_BIN",
        EngineSource::Bundled => "bundled",
        EngineSource::Path => "PATH",
        EngineSource::SiblingCheckout => "sibling checkout",
    }
}

pub(crate) fn content_audit_path(state: &ContentAuditState) -> Option<&str> {
    match state {
        ContentAuditState::Located { path, .. }
        | ContentAuditState::OverrideMissing { path }
        | ContentAuditState::Mismatch { path, .. } => Some(path),
        _ => None,
    }
}

/// Whether the content-audit binary passed the exact `--version` pin:
/// `None` when no gate has run yet. The full commit remains acquisition
/// evidence because the runtime version cannot prove it.
pub fn content_audit_pin_matches(f: &Facts) -> Option<bool> {
    match &f.content_audit.state {
        ContentAuditState::Located { tool_id, .. } => Some(*tool_id == f.content_audit.pin.version),
        ContentAuditState::Mismatch { .. } => Some(false),
        _ => None,
    }
}

const FIX_CONTENT_AUDIT: &str = "Build the pinned boris-content-audit (scripts/fetch-content-audit.sh) and put it on PATH or point CV_CONTENT_AUDIT_BIN at it, then reopen the workspace. Existing .cv/content-audit evidence stays readable without it.";

fn mib(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn evidence_count_lines(mut item: Item, h: &ContentAuditHealth) -> Item {
    let lifecycle = [
        ("running", h.running),
        ("interrupted", h.interrupted),
        ("refused", h.refused),
        ("finished", h.finished),
        ("unknown lifecycle", h.unknown_lifecycle),
    ];
    for (label, count) in lifecycle {
        if count > 0 {
            item = item.line(label, count.to_string());
        }
    }
    let reports = [
        ("intact", h.intact),
        ("superseded", h.superseded),
        ("partial", h.partial),
        ("corrupt", h.corrupt),
        ("missing", h.missing),
        ("oversized", h.oversized),
        ("not completion evidence", h.not_completion),
        ("not applicable", h.not_applicable),
    ];
    for (label, count) in reports {
        if count > 0 {
            item = item.line(label, count.to_string());
        }
    }
    item
}

fn content_audit_evidence_items(f: &Facts) -> Vec<Item> {
    let Some(h) = &f.store.content_audit else {
        return vec![
            Item::new(
                "content-audit.evidence.runs",
                "Evidence runs",
                "not scanned",
            )
            .tone(Tone::Dim)
            .say("Open a workspace to inspect .cv/content-audit/ without mutating it."),
        ];
    };
    let degraded = h.scan_error.is_some()
        || h.unreadable_runs > 0
        || h.corrupt > 0
        || h.partial > 0
        || h.missing > 0
        || h.oversized > 0;
    let mut runs = if let Some(e) = &h.scan_error {
        Item::new(
            "content-audit.evidence.runs",
            "Evidence runs",
            "scan failed",
        )
        .tone(Tone::Error)
        .badge("error", Tone::Error)
        .line("scan error", e.clone())
    } else {
        let n = h.runs.unwrap_or_default();
        let mut item = Item::new(
            "content-audit.evidence.runs",
            "Evidence runs",
            match n {
                0 => "none".to_string(),
                1 => "1 run".to_string(),
                n => format!("{n} runs"),
            },
        )
        .say("Run directories under .cv/content-audit/, read without taking their run locks. Running/interrupted state is reconstructed from per-run locks; the namespace itself has no single writer lock.");
        if n == 0 {
            item = item.tone(Tone::Dim);
        }
        if h.unreadable_runs > 0 {
            item = item.line("unreadable run.json", h.unreadable_runs.to_string());
        }
        item
    };
    if degraded && h.scan_error.is_none() {
        runs = runs.tone(Tone::Warn).badge("degraded", Tone::Warn);
    }
    runs = evidence_count_lines(runs, h);

    let latest = match &h.latest {
        None => Item::new("content-audit.evidence.latest", "Latest run", "none").tone(Tone::Dim),
        Some(latest) => {
            let mut item = Item::new(
                "content-audit.evidence.latest",
                "Latest run",
                format!(
                    "{} · {} · {}",
                    latest.run_id,
                    latest.lifecycle.label(),
                    latest.report_state.label()
                ),
            );
            if matches!(
                latest.report_state,
                ContentAuditReportState::Partial
                    | ContentAuditReportState::Corrupt
                    | ContentAuditReportState::Missing
                    | ContentAuditReportState::Oversized
            ) {
                item = item.tone(Tone::Warn).badge("degraded", Tone::Warn);
            }
            if let Some(exit) = &latest.exit {
                item = item.line("exit", exit.clone());
            }
            if let Some(ms) = latest.duration_ms {
                item = item.line("duration", format!("{ms} ms"));
            }
            for missing in latest.missing.iter().take(3) {
                item = item.line("missing", missing.clone());
            }
            for problem in latest.problems.iter().take(3) {
                item = item.line("problem", problem.clone());
            }
            item
        }
    };

    let retention = Item::new(
        "content-audit.evidence.retention",
        "Retention",
        format!("{} in report trees", mib(h.report_bytes)),
    )
    .line("entries", h.report_entries.to_string())
    .line(
        "policy",
        format!(
            "at most {} runs and {} across report trees; one tree is oversized above {} or {} entries",
            h.retention_max_runs,
            mib(h.retention_max_report_bytes),
            mib(h.retention_max_run_report_bytes),
            h.retention_max_entries
        ),
    )
    .say("Retention is explicit, never a side effect of scanning. Newest usable evidence in each audit series is protected so a later delta input cannot disappear silently.");

    vec![runs, latest, retention]
}

fn content_audit_items(f: &Facts) -> Vec<Item> {
    let ca = &f.content_audit;
    let pin = format!("{} @ {}", ca.pin.version, ca.pin.vcs_revision);
    let state = &ca.state;
    let status = match state {
        ContentAuditState::NoWorkspace => Item::new("content-audit.status", "Not located yet", "no workspace")
            .tone(Tone::Dim)
            .badge("idle", Tone::Dim)
            .say("No workspace is open, so nothing has looked for boris-content-audit. Open one with Open workspace… (mod+shift+O) or launch with --project <dir>."),
        ContentAuditState::Located {
            tool_id,
            source,
            path,
            ..
        } => Item::new("content-audit.status", tool_id.clone(), source.clone())
            .tone(Tone::Ok)
            .badge("OK", Tone::Ok)
            .line("binary", path.clone())
            .line("pin", pin.clone())
            .say("The binary passed the exact --version gate. --build-info was recorded as provenance evidence, but the runtime version cannot prove the full pinned commit."),
        ContentAuditState::Absent { searched } => Item::new(
            "content-audit.status",
            "boris-content-audit not found",
            format!("{} searched", searched.len()),
        )
        .tone(Tone::Error)
        .badge("absent", Tone::Error)
        .say(FIX_CONTENT_AUDIT),
        ContentAuditState::OverrideMissing { path } => {
            Item::new("content-audit.status", "CV_CONTENT_AUDIT_BIN is not an executable", path.clone())
                .tone(Tone::Error)
                .badge("absent", Tone::Error)
                .say("An explicit override never falls through to another content-audit binary: fix or unset CV_CONTENT_AUDIT_BIN, then reopen the workspace.")
        }
        ContentAuditState::Mismatch {
            found,
            want,
            path,
            source,
        } => Item::new("content-audit.status", found.clone(), format!("pinned {want}"))
            .tone(Tone::Warn)
            .badge("mismatch", Tone::Warn)
            .line("found", found.clone())
            .line("want", pin.clone())
            .line("located via", source.clone())
            .line("binary", path.clone())
            .say(FIX_CONTENT_AUDIT),
        ContentAuditState::Failed { error } => Item::new("content-audit.status", "Content-audit gate failed", error.clone())
            .tone(Tone::Error)
            .badge("failed", Tone::Error)
            .line("error", error.clone())
            .say(FIX_CONTENT_AUDIT),
    };
    let mut out = vec![status];
    if let Some(p) = content_audit_path(state) {
        out.push(Item::new("content-audit.path", "Binary", p).path());
    }
    match state {
        ContentAuditState::Located { source, .. } | ContentAuditState::Mismatch { source, .. } => {
            out.push(
                Item::new("content-audit.source", "Located via", source.clone())
                    .say(format!("Found through {source}."))
                    .say("Search order: CV_CONTENT_AUDIT_BIN, then the app's bundled engines/, then PATH, then a sibling checkout (only with CV_CONTENT_AUDIT_SIBLING=1). The first that exists is gated; a mismatch never falls through to the next."),
            );
        }
        ContentAuditState::OverrideMissing { .. } => {
            out.push(
                Item::new(
                    "content-audit.source",
                    "Located via",
                    "CV_CONTENT_AUDIT_BIN",
                )
                .say("An explicit override is the only candidate tried; it never falls through."),
            );
        }
        _ => {}
    }
    match state {
        ContentAuditState::Located {
            tool_id,
            build_info_raw,
            ..
        } => {
            out.push(Item::new(
                "content-audit.version",
                "--version",
                tool_id.clone(),
            ));
            if let Some(raw) = build_info_raw {
                out.push(
                    Item::new("content-audit.build-info", "--build-info", "recorded")
                        .line("stdout", raw.clone())
                        .say("Build provenance is evidence only. Dirty or short local revision spellings are not a usability gate; acquisition verifies the full pinned commit."),
                );
            }
        }
        ContentAuditState::Mismatch { found, .. } => {
            out.push(
                Item::new("content-audit.version", "--version", found.clone()).tone(Tone::Warn),
            );
        }
        _ => {}
    }
    let mut pin_item = Item::new("content-audit.pin", "Pin", ca.pin.version.clone())
        .line("commit", ca.pin.vcs_revision.clone())
        .line("Boris grammar", ca.grammar_pin.clone())
        .say("The one content-audit tool this build accepts. Boris validate/check remains the publication authority; content-audit findings are advisory evidence and never block publishing.");
    pin_item = match content_audit_pin_matches(f) {
        Some(true) => pin_item.badge("match", Tone::Ok),
        Some(false) => pin_item.badge("differs", Tone::Warn),
        None => pin_item.badge("unchecked", Tone::Dim),
    };
    out.push(pin_item);
    out.push(
        Item::new("content-audit.platforms", "Platform support", ca.platforms.clone())
            .badge("macOS/Linux", Tone::Dim)
            .say("Windows is unsupported until both upstream and Capture Vector have native evidence. Markdown, Textile, and Cooklang are explicit one-family runs."),
    );
    if let Some(root) = &ca.content_root {
        let mut workspace = Item::new("content-audit.workspace", "Workspace input", root.clone());
        workspace = if root == "." {
            workspace
                .tone(Tone::Error)
                .badge("unsupported", Tone::Error)
                .say("A root-input workspace is refused before spawning the audit. Move content below a named root such as content/ and open that workspace shape; absent evidence is never treated as a clean audit.")
        } else {
            workspace
                .badge("named root", Tone::Ok)
                .say("The audit receives this named content root below the project root. Run orchestration never silently creates or edits policy or treats one page family as another.")
        };
        out.push(workspace);
    }

    let mut candidates = ca.candidates.clone();
    if candidates.is_empty()
        && let ContentAuditState::Absent { searched } = state
    {
        candidates = searched
            .iter()
            .map(|p| (EngineSource::Path, p.clone()))
            .collect();
    }
    let mut search = Item::new(
        "content-audit.search",
        "Search order",
        match candidates.len() {
            0 => "not searched".to_string(),
            1 => "1 candidate".to_string(),
            n => format!("{n} candidates"),
        },
    );
    let used = content_audit_path(state);
    for (src, p) in &candidates {
        let hit = used == Some(p.as_str());
        search.lines.push(ReadingLine {
            label: Some(
                if hit {
                    "used"
                } else {
                    content_audit_source_label(src)
                }
                .into(),
            ),
            text: p.clone(),
            tone: if hit { Tone::Ok } else { Tone::Dim },
            mono: true,
        });
    }
    out.push(search);
    out.extend(content_audit_evidence_items(f));
    out
}

fn yes_no(key: &str, label: &str, on: bool, off_tone: Tone, why: &str) -> Item {
    let i = Item::new(key, label, "");
    if on {
        i.badge("yes", Tone::Ok)
            .say("The probe saw this work on this machine.")
    } else {
        i.badge("no", off_tone).say(why)
    }
}

fn probe_items(f: &Facts) -> Vec<Item> {
    let Some(p) = &f.probe else {
        let why = match &f.engine {
            EngineState::Fixture { .. } => "Fixture demo: there is no binary to probe.",
            EngineState::Locating => "The probe runs once the engine passes its gate.",
            EngineState::NotStarted => "Open a workspace to locate and probe an engine.",
            _ => "The engine did not pass its gate, so nothing was probed.",
        };
        return vec![
            Item::new("probe.none", "Not probed", why)
                .tone(Tone::Dim)
                .say(why),
        ];
    };
    let mut evidence = Item::new(
        "probe.evidence",
        "Probe evidence",
        format!("{} observations", p.evidence.len()),
    )
    .say("What each probe observed, verbatim. The watch and validate probes run in a scratch directory, never in the workspace.");
    for e in &p.evidence {
        evidence = evidence.line("observed", e.clone());
    }
    vec![
        Item::new("probe.os", "OS", p.os.clone()),
        Item::new(
            "probe.watch-mode",
            "Watch mode",
            if p.native_watch {
                "watch-json"
            } else {
                "one-shot"
            },
        )
        .badge(
            if p.native_watch { "native" } else { "fallback" },
            if p.native_watch { Tone::Ok } else { Tone::Warn },
        )
        .say(if p.native_watch {
            "Boris streams rebuilds over watch --watch-json."
        } else {
            "A file watcher runs one-shot builds; there is no watch session."
        }),
        yes_no(
            "probe.watch",
            "watch",
            p.caps.watch,
            Tone::Warn,
            "The engine did not complete the watch handshake here; rebuilds run one-shot instead.",
        ),
        yes_no(
            "probe.serve",
            "serve",
            p.caps.serve,
            Tone::Dim,
            "watch --serve was refused; previews are not served.",
        ),
        yes_no(
            "probe.authoring",
            "authoring (validate)",
            p.caps.authoring,
            Tone::Warn,
            "boris validate did not run as expected; authoring checks are unavailable.",
        ),
        yes_no(
            "probe.writes",
            "content writes",
            p.caps.writes,
            Tone::Error,
            "The workspace is not writable: saves and promotions refuse.",
        ),
        evidence,
    ]
}

fn watch_exit_label(exit: WatchExit) -> String {
    match exit {
        WatchExit::Exited { code } if (0..=3).contains(&code) => {
            exit_label(ExitClass::from_code(code)).into()
        }
        WatchExit::Exited { code } => format!("exit code {code}"),
        WatchExit::Signaled { signal } => format!("signal {signal}"),
        WatchExit::Killed => "killed by us".into(),
    }
}

fn exit_label(e: ExitClass) -> &'static str {
    match e {
        ExitClass::Ok => "0 (ok)",
        ExitClass::ContentFailure => "1 (content)",
        ExitClass::UsageError => "2 (usage)",
        ExitClass::IoFailure => "3 (I/O)",
    }
}

fn diagnostic_text(d: &Diagnostic) -> String {
    match &d.span {
        Some(s) => format!("{}: {}:{}:{}: {}", d.code, s.path, s.line, s.col, d.message),
        None => format!("{}: {}", d.code, d.message),
    }
}

fn watch_items(f: &Facts, w: &WatchLog) -> Vec<Item> {
    let mode = match &f.probe {
        Some(p) if !p.native_watch => "one-shot",
        _ => "watch-json",
    };
    let state = if w.live() {
        Item::new("watch.state", "Live", mode)
            .tone(Tone::Ok)
            .badge("live", Tone::Ok)
    } else if w.dead {
        Item::new("watch.state", "Watch session died", "last snapshot")
            .tone(Tone::Warn)
            .badge("dead", Tone::Warn)
            .say("Run Restart watch (reopen workspace) to start a new session. If it dies again, the last failure below says why.")
    } else if let Some(r) = &w.ended {
        Item::new("watch.state", "Ended", format!("{r:?}"))
            .tone(Tone::Dim)
            .badge("ended", Tone::Dim)
    } else {
        Item::new("watch.state", "Never started", "no handshake")
            .tone(Tone::Dim)
            .badge("none", Tone::Dim)
            .say("A watch starts once the engine passes its gate.")
    };
    let mut out = vec![state];
    if let Some(s) = &w.session {
        out.push(Item::new("watch.session", "Session", s.clone()));
        out.push(
            Item::new(
                "watch.handshake",
                "Handshake",
                w.compiler.clone().unwrap_or_default(),
            )
            .line("schema", w.schema.unwrap_or_default().to_string()),
        );
    }
    if let Some(c) = &w.last_cursor {
        out.push(
            Item::new("watch.cursor", "Last cursor", format!("#{}", c.seq))
                .line("session", c.session.0.clone())
                .line("engine events", w.engine_events.to_string()),
        );
    }
    if let Some(r) = &w.ended {
        out.push(Item::new("watch.ended", "Session end", format!("{r:?}")));
    }
    if let Some(exit) = w.watch_exit {
        let t = match exit {
            WatchExit::Exited { code: 0 } | WatchExit::Killed => Tone::Dim,
            WatchExit::Exited { .. } | WatchExit::Signaled { .. } => Tone::Warn,
        };
        out.push(
            Item::new(
                "watch.process-exit",
                "Watch process exit",
                watch_exit_label(exit),
            )
            .tone(t),
        );
    }
    if let Some((verb, exit)) = &w.last_verb {
        let t = if *exit == ExitClass::Ok {
            Tone::Normal
        } else {
            Tone::Warn
        };
        out.push(
            Item::new("watch.verb-exit", "Last verb exit", exit_label(*exit))
                .tone(t)
                .line("verb", verb.clone()),
        );
    }
    let fatal = match &w.fatal {
        None => Item::new("watch.fatal", "Last fatal failure", "none").tone(Tone::Dim),
        Some(fl) => {
            let n = fl.diagnostics.len();
            let mut i = Item::new(
                "watch.fatal",
                "Last fatal failure",
                format!("{n} diagnostic{}", if n == 1 { "" } else { "s" }),
            )
            .line("phase", format!("{:?} build", fl.phase).to_lowercase())
            .tone(Tone::Error)
            .badge("fatal", Tone::Error);
            if fl.from_followup {
                i = i.say("The failure carried no diagnostics; these come from the one-shot build that followed it.");
            } else if n == 0 {
                i = i.say("Boris reported the failure without diagnostics. Activity has the raw build output.");
            }
            for d in &fl.diagnostics {
                let tone = match d.severity {
                    Severity::Error => Tone::Error,
                    Severity::Warning => Tone::Warn,
                    Severity::Note => Tone::Dim,
                };
                i.lines.push(ReadingLine {
                    label: Some(format!("{:?}", d.severity).to_lowercase()),
                    text: diagnostic_text(d),
                    tone,
                    mono: true,
                });
            }
            i.diagnostics = fl.diagnostics.clone();
            i
        }
    };
    out.push(fatal);
    out
}

fn app_items(f: &Facts) -> Vec<Item> {
    let a = &f.app;
    vec![
        Item::new("app.version", "Capture Vector", a.version.clone()),
        if a.vcs_revision.is_empty() {
            Item::new("app.vcs", "Commit", "unstamped")
                .say("A plain cargo build carries no commit; release builds stamp one.")
        } else {
            Item::new("app.vcs", "Commit", a.vcs_revision.clone())
        },
        Item::new("app.target", "Target", a.target.clone()).line("profile", a.profile.clone()),
        Item::new("app.toolchain", "Rust", a.toolchain.clone())
            .line("pinned by", "rust-toolchain.toml"),
        Item::new("app.logging", "Logging", a.logging.clone())
            .say("CV_LOG=<level> logs JSONL to stderr; CV_LOG_FILE=<path> writes it to a file instead."),
        Item::new("app.bundle", "Support bundle", "palette")
            .say("Run Copy Doctor support bundle from the command palette (mod+K).")
            .say("Copies a JSON report of every section here to the clipboard, for an issue or a support thread.")
            .say("Left out: page bodies, absolute paths of the engine, migration lab, content audit and their search order (they come from PATH, CV_BORIS_BIN, CV_MIGRATION_LAB_BIN and CV_CONTENT_AUDIT_BIN), environment values, and any field whose name looks like a secret. The workspace root and home directory are replaced by placeholders."),
    ]
}

pub struct DoctorModule {
    feed: Feed,
    watch: WatchLog,
}

impl DoctorModule {
    pub fn new(feed: Feed) -> Self {
        Self {
            feed,
            watch: WatchLog::default(),
        }
    }

    pub fn watch(&self) -> &WatchLog {
        &self.watch
    }

    fn items(&self, s: Section) -> Vec<Item> {
        let f = self.feed.get();
        match s {
            Section::Engine => engine_items(&f),
            Section::Lab => lab_items(&f),
            Section::ContentAudit => content_audit_items(&f),
            Section::Probe => probe_items(&f),
            Section::Watch => watch_items(&f, &self.watch),
            Section::Store => store_items(&f),
            Section::App => app_items(&f),
        }
    }

    fn find(&self, key: &str) -> Option<Item> {
        let prefix = key.split('.').next()?;
        let (s, _, _) = SECTIONS.iter().find(|(_, k, _)| *k == prefix)?;
        self.items(*s).into_iter().find(|i| i.key == key)
    }
}

impl Module for DoctorModule {
    fn spec(&self) -> ModuleSpec {
        ModuleSpec {
            id: ID,
            title: "Doctor",
            slot: Slot::Utility,
        }
    }

    fn nav(&self) -> NavModel {
        NavModel {
            items: SECTIONS
                .iter()
                .map(|(s, key, label)| {
                    let problems = self.items(*s).iter().filter(|i| i.problem()).count();
                    NavItem {
                        key: (*key).into(),
                        label: (*label).into(),
                        count: (problems > 0).then_some(problems as u64),
                    }
                })
                .collect(),
        }
    }

    fn list_len(&self, nav: Option<&str>) -> usize {
        self.items(section(nav)).len()
    }

    fn row(&self, nav: Option<&str>, index: usize) -> RowModel {
        let Some(i) = self.items(section(nav)).into_iter().nth(index) else {
            return RowModel::default();
        };
        let rail = i.problem().then(|| i.severity());
        let (title, detail) = if i.path {
            (i.value, i.label)
        } else {
            (i.label, i.value)
        };
        RowModel {
            key: i.key,
            title,
            detail,
            badge: i.badge,
            tone: i.tone,
            rail,
            path: i.path,
        }
    }

    fn index_of_key(&self, nav: Option<&str>, key: &str) -> Option<usize> {
        self.items(section(nav)).iter().position(|i| i.key == key)
    }

    fn reading(&self, key: &str) -> ReadingModel {
        let Some(i) = self.find(key) else {
            return ReadingModel::default();
        };
        let crumb = SECTIONS
            .iter()
            .find(|(_, k, _)| key.starts_with(&format!("{k}.")))
            .map(|(_, _, l)| (*l).to_string());
        let mut lines = Vec::new();
        if !i.value.is_empty() {
            lines.push(ReadingLine {
                label: Some(if i.path { "path" } else { "value" }.into()),
                text: i.value.clone(),
                tone: i.tone,
                mono: i.path,
            });
        }
        lines.extend(i.lines);
        ReadingModel {
            title: i.label,
            lines,
            breadcrumbs: ["Doctor".to_string()].into_iter().chain(crumb).collect(),
            markdown: None,
        }
    }

    fn inspector(&self, key: &str) -> InspectorModel {
        let Some(i) = self.find(key) else {
            return InspectorModel::default();
        };
        InspectorModel {
            badges: i.badge.into_iter().collect(),
            fields: vec![("fact".into(), i.key)],
            diagnostics: i.diagnostics,
            lists: Vec::new(),
        }
    }
}

impl EventIngestPort for DoctorModule {
    fn ingest(&mut self, env: &Envelope) -> bool {
        self.watch.ingest(env)
    }
}

impl ActivationPort for DoctorModule {
    fn activated(&mut self) {
        self.feed.refresh_store();
    }
}

impl CommandPort for DoctorModule {
    fn commands(&self) -> Vec<CommandSpec> {
        let mut out = vec![CommandSpec::new(COPY_BUNDLE, "Copy Doctor support bundle")];
        if self.feed.get().store.root.is_some() {
            out.push(CommandSpec::new(
                REBUILD_INDEX,
                "Rebuild local indexes from .cv JSONL",
            ));
        }
        out
    }

    fn run(&mut self, command: &str) -> Vec<Intent> {
        if command == REBUILD_INDEX {
            return vec![
                Intent::progress("Rebuilding local indexes from .cv JSONL…"),
                Intent::RebuildIndexes,
            ];
        }
        if command != COPY_BUNDLE {
            return Vec::new();
        }
        self.feed.refresh_store();
        let text = bundle::render(&self.feed.get(), &self.watch);
        vec![
            Intent::Outcome(format!(
                "Support bundle copied ({} bytes). Page bodies, engine/lab paths and environment values are left out.",
                text.len()
            )),
            Intent::Copy(text),
        ]
    }
}

impl RowReferencePort for DoctorModule {
    fn contains(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    fn link(&self, _key: &str) -> Option<Link> {
        None
    }

    fn source(&self, _key: &str) -> Option<String> {
        None
    }
}
