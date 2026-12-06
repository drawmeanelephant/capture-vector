//! `ProcessEngine` — the `RawSubprocess` adapter behind the `Engine` port.

use crate::emit::Emitter;
use crate::error::{EngineError, Result};
use crate::exit::ExitOutcome;
use crate::fallback::{self, FallbackStart, build_event};
use crate::locate::{EngineIdentity, Locator};
use crate::paths::canonicalize_with_missing;
use crate::probe::{CapabilityReport, PROBE_TIMEOUT, WatchMode, probe};
use crate::proc::CancelToken;
use crate::ring::{DEFAULT_RING, Resume};
use crate::secrets::{SecretSource, SignOutput, nostr_sign};
use crate::snapshot::DiskTruth;
use crate::verbs::{IR_DIR, VerbOutput, argv, flag_value, run_argv, verb_name};
use crate::watch::WatchStart;
use cv_core::engine::{BORIS_PIN, BorisPin};
use cv_core::engine::{
    Engine, EngineCaps, EngineInfo, EventSink, ExitClass, Fingerprint, MoveOutcome,
    NostrSignOutput as CoreNostrSignOutput, PageDraft, PageMove, RemoveOutcome, Verb, WatchHandle,
    WriteOutcome,
};
use cv_core::events::engine::{BuildPhase, EngineEvent, VerbReport};
use cv_core::events::{BuildId, Cursor};
use cv_core::id::WorkspaceId;
use cv_core::rules::ArtifactSet;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

mod output_partition;

const WORKSPACE_PROFILE: &str = "boris.json";
pub(crate) use output_partition::transient_suffixes;
use output_partition::{
    read_profile, validate_output_path, validate_verb_output_paths, validate_watch_output_paths,
};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub root: PathBuf,
    pub workspace: WorkspaceId,
    pub locator: Locator,
    pub pin: BorisPin,
    /// Workspace-relative HTML output tree (Boris default `dist`).
    pub html_dir: String,
    /// Workspace-relative content input the write path stages under.
    pub content_input: PathBuf,
    /// Extra args for `boris watch --watch-json` (e.g. `--serve`).
    pub watch_args: Vec<String>,
    pub ring_capacity: usize,
    pub handshake_timeout: Duration,
    pub probe_timeout: Duration,
    pub poll_interval: Duration,
}

impl EngineConfig {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            workspace: WorkspaceId(root.to_string_lossy().into_owned()),
            locator: Locator::from_env(&root),
            root,
            pin: BORIS_PIN,
            html_dir: "dist".into(),
            content_input: PathBuf::from("content"),
            watch_args: vec![],
            ring_capacity: DEFAULT_RING,
            handshake_timeout: Duration::from_secs(10),
            probe_timeout: PROBE_TIMEOUT,
            poll_interval: Duration::from_millis(500),
        }
    }
}

pub struct ProcessEngine {
    cfg: EngineConfig,
    identity: EngineIdentity,
    report: CapabilityReport,
    emitter: Arc<Emitter>,
    watch_live: Arc<AtomicBool>,
    runs: AtomicU64,
}

impl ProcessEngine {
    /// Locate + gate + probe. Fails on any mismatch; never runs unpinned.
    pub fn start(cfg: EngineConfig) -> Result<Self> {
        let identity = cfg.locator.locate(&cfg.root, cfg.pin)?;
        let report = probe(
            &identity.path,
            &cfg.root,
            &cfg.content_input,
            cfg.probe_timeout,
        );
        Ok(Self::with_report(cfg, identity, report))
    }

    /// Skip probing with a known report (tests, or a cached probe).
    pub fn with_report(
        cfg: EngineConfig,
        identity: EngineIdentity,
        report: CapabilityReport,
    ) -> Self {
        Self {
            emitter: Arc::new(Emitter::new(cfg.workspace.clone(), cfg.ring_capacity)),
            cfg,
            identity,
            report,
            watch_live: Arc::new(AtomicBool::new(false)),
            runs: AtomicU64::new(0),
        }
    }

    pub fn identity(&self) -> &EngineIdentity {
        &self.identity
    }
    pub fn report(&self) -> &CapabilityReport {
        &self.report
    }
    pub fn root(&self) -> &Path {
        &self.cfg.root
    }
    /// The HTML output tree the watch writes: the scheduler's seat.
    pub fn html_dir(&self) -> &str {
        &self.cfg.html_dir
    }
    pub fn content_input(&self) -> &Path {
        &self.cfg.content_input
    }

    /// The IR projection the live session runs beside its watch: Boris
    /// IR mode into [`IR_DIR`], over the content root the watch was given.
    pub fn ir_projection(&self) -> Verb {
        Verb::Ir {
            out: IR_DIR.into(),
            input: flag_value(&self.cfg.watch_args, "--input").map(String::from),
        }
    }
    /// The next envelope will carry `(session, seq)` = this cursor.
    pub fn cursor(&self) -> Cursor {
        self.emitter.cursor()
    }
    /// Replay from the bounded ring, or `Resync`.
    pub fn resume(&self, seen: &Cursor) -> Resume {
        self.emitter.resume(seen)
    }
    pub fn ring_capacity(&self) -> usize {
        self.emitter.ring().capacity()
    }

    /// Ordinary content mutation participates in the same cross-process
    /// workspace critical section as adoption. Acquisition is bounded by
    /// cv-store's settling window, so contention is an honest retryable
    /// refusal rather than an indefinite wait or an unlocked write.
    fn workspace_mutation_lock(
        &self,
    ) -> Result<cv_store::workspace_mutation::WorkspaceMutationLock> {
        cv_store::workspace_mutation::lock_for_content_mutation(&self.cfg.root).map_err(|e| {
            if e.kind() == std::io::ErrorKind::WouldBlock {
                EngineError::Refused(
                    "workspace is busy with another mutation or migration adoption; try again when it completes"
                        .into(),
                )
            } else {
                EngineError::Refused(format!(
                    "workspace mutation lock evidence is unavailable before the write: {e}"
                ))
            }
        })
    }

    pub fn disk_truth(&self) -> DiskTruth {
        self.emitter.bump_epoch();
        crate::snapshot::read(&self.cfg.root, &self.cfg.html_dir)
    }

    fn workspace_profile(&self) -> Result<Option<&'static str>> {
        match std::fs::symlink_metadata(self.cfg.root.join(WORKSPACE_PROFILE)) {
            Ok(metadata) if metadata.is_file() && !cv_store::paths::is_link(&metadata) => {
                Ok(Some(WORKSPACE_PROFILE))
            }
            Ok(_) => Err(EngineError::Refused(
                "workspace publication profile boris.json must be a regular file".into(),
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn resolved_argv(&self, verb: &Verb, format_flag: Option<&str>) -> Result<Vec<String>> {
        let mut args = argv(verb)?;
        if matches!(verb, Verb::Build | Verb::Validate)
            && let Some(profile) = self.workspace_profile()?
        {
            args.extend(["--profile".into(), profile.into()]);
        }
        args.extend(format_flag.map(String::from));
        validate_verb_output_paths(&self.cfg, verb, &args)?;
        Ok(args)
    }

    // The Pages projection uses the same source and format as the managed
    // watch. Boris forbids --profile with --out, so forward only its input
    // settings to the existing staged IR build.
    fn resolve_ir_input<'a>(
        &self,
        verb: &'a Verb,
    ) -> Result<(Cow<'a, Verb>, Option<&'static str>)> {
        let Verb::Ir { out, input } = verb else {
            return Ok((Cow::Borrowed(verb), None));
        };
        if out != IR_DIR {
            return Ok((Cow::Borrowed(verb), None));
        }
        let watch = &self.cfg.watch_args;
        let profile_name = match flag_value(watch, "--profile") {
            Some(profile) => profile,
            None => match self.workspace_profile()? {
                Some(profile) => profile,
                None => return Ok((Cow::Borrowed(verb), None)),
            },
        };
        let (path, profile) = read_profile(&self.cfg, profile_name)?;
        let raw_input = input
            .as_deref()
            .or(profile.input.as_deref())
            .unwrap_or("content");
        let format_flag = if watch.iter().any(|flag| flag == "--textile") {
            Some("--textile")
        } else if watch.iter().any(|flag| flag == "--cooklang") {
            Some("--cooklang")
        } else {
            match profile.input_format {
                Some(cv_contracts::profile::InputFormat::Cook) => Some("--cooklang"),
                Some(cv_contracts::profile::InputFormat::Textile) => Some("--textile"),
                _ => None,
            }
        };
        // For the default profile, preserve workspace-relative arguments.
        // An explicit profile can live in a subdirectory and its input is
        // relative to that directory, including any watch --input override.
        let input = if profile_name == WORKSPACE_PROFILE {
            raw_input.to_string()
        } else {
            crate::paths::strip_verbatim(path.with_file_name(raw_input))
                .to_string_lossy()
                .into_owned()
        };
        Ok((
            Cow::Owned(Verb::Ir {
                out: out.clone(),
                input: Some(input),
            }),
            format_flag,
        ))
    }

    fn invoke(&self, verb: &Verb, args: &[String], cancel: &CancelToken) -> Result<VerbOutput> {
        let _content_mutation = if crate::verbs::may_mutate_content(verb) {
            Some(self.workspace_mutation_lock()?)
        } else {
            None
        };
        run_argv(&self.identity.path, &self.cfg.root, args, cancel)
    }

    /// Run a verb, returning verbatim stdout/stderr (Activity renders
    /// these as-is). Emits nothing.
    pub fn run_verb(&self, verb: &Verb, cancel: &CancelToken) -> Result<VerbOutput> {
        let (verb, format_flag) = self.resolve_ir_input(verb)?;
        let args = self.resolved_argv(&verb, format_flag)?;
        self.invoke(&verb, &args, cancel)
    }

    /// `Engine::run` with cancellation. Build verbs emit
    /// `BuildFinished`/`BuildFailed`; every completed verb ends with
    /// `VerbFinished`, while a failure before a Boris exit lands as
    /// `VerbFailed` so the stream never silently consumes cursor events.
    pub fn run_cancellable(
        &self,
        verb: &Verb,
        sink: EventSink,
        cancel: &CancelToken,
    ) -> Result<ExitClass> {
        self.run_cancellable_caused(verb, sink, cancel, None, false)
    }

    /// `Engine::run_reported` with cancellation: as `run_cancellable`,
    /// but the terminal envelope is `VerbReported`.
    pub fn run_reported_cancellable(
        &self,
        verb: &Verb,
        sink: EventSink,
        cancel: &CancelToken,
    ) -> Result<ExitClass> {
        self.run_cancellable_caused(verb, sink, cancel, None, true)
    }

    fn run_cancellable_caused(
        &self,
        verb: &Verb,
        mut sink: EventSink,
        cancel: &CancelToken,
        cause: Option<&cv_core::events::EventId>,
        report: bool,
    ) -> Result<ExitClass> {
        match self.run_cancellable_inner(verb, &mut sink, cancel, cause, report) {
            Ok(exit) => Ok(exit),
            Err(e) => {
                self.emitter.emit_caused(
                    &mut sink,
                    None,
                    None,
                    EngineEvent::VerbFailed {
                        verb: verb_name(verb),
                        error: e.to_string(),
                        operation: None,
                    },
                    cause,
                );
                Err(e)
            }
        }
    }

    fn run_cancellable_inner(
        &self,
        verb: &Verb,
        sink: &mut EventSink,
        cancel: &CancelToken,
        cause: Option<&cv_core::events::EventId>,
        report: bool,
    ) -> Result<ExitClass> {
        let (verb, format_flag) = self.resolve_ir_input(verb)?;
        let args = self.resolved_argv(&verb, format_flag)?;
        let staged = crate::ir::staged_verb(&verb)?;
        let out = if let Some(staged) = &staged {
            let staged_args = self.resolved_argv(staged, format_flag)?;
            crate::ir::prepare(&self.cfg.root)?;
            self.invoke(staged, &staged_args, cancel)?
        } else {
            self.invoke(&verb, &args, cancel)?
        };
        let exit = out
            .outcome
            .class()
            .ok_or(EngineError::Abnormal(out.outcome))?;
        if let Verb::Ir { out, .. } = verb.as_ref() {
            if exit == ExitClass::Ok {
                if let Err(e) = crate::ir::publish(&self.cfg.root, out) {
                    crate::ir::cleanup(&self.cfg.root);
                    return Err(e);
                }
            } else {
                crate::ir::cleanup(&self.cfg.root);
            }
        }
        let n = self.runs.fetch_add(1, Ordering::SeqCst) + 1;
        let build = BuildId(format!("{}:r{n}", self.emitter.session().0));
        if args.first().map(String::as_str) == Some("build") {
            let ev = build_event(&out, BuildPhase::Initial, &build);
            self.emitter
                .emit_caused(sink, None, Some(build.clone()), ev, cause);
        }
        let terminal = if report {
            EngineEvent::VerbReported(VerbReport {
                verb: verb_name(&verb),
                argv: args,
                exit,
                code: match out.outcome {
                    ExitOutcome::Exited { code } => Some(code),
                    _ => None,
                },
                duration_ms: out.duration_ms,
                stdout: VerbReport::bounded_stdout(&out.stdout),
                stderr: out.stderr,
                operation: None,
            })
        } else {
            EngineEvent::VerbFinished {
                verb: verb_name(&verb),
                exit,
            }
        };
        self.emitter
            .emit_caused(sink, None, Some(build), terminal, cause);
        Ok(exit)
    }

    /// `boris nostr plan --profile PROFILE` with full stdout returned outside
    /// the bounded event stream. No secret or network is involved; the unsigned
    /// artifact is produced entirely by Boris.
    pub fn plan_nostr(&self, profile: &str, cancel: &CancelToken) -> Result<SignOutput> {
        if profile.contains('/') || cv_store::paths::portable_relative(profile).is_err() {
            return Err(EngineError::Refused(
                "Nostr publication profile must be a workspace-root file".into(),
            ));
        }
        let verb = Verb::Custom {
            name: "nostr".into(),
            args: vec!["plan".into(), "--profile".into(), profile.into()],
        };
        let args = self.resolved_argv(&verb, None)?;
        let out = self.invoke(&verb, &args, cancel)?;
        Ok(SignOutput {
            outcome: out.outcome,
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }

    pub fn sign_nostr(
        &self,
        plan: &Path,
        out: Option<&Path>,
        secrets: &dyn SecretSource,
        cancel: &CancelToken,
    ) -> Result<SignOutput> {
        if let Some(out) = out {
            let rel_owned;
            let rel = if out.is_absolute() {
                let root = canonicalize_with_missing(&self.cfg.root)?;
                let absolute = canonicalize_with_missing(out)?;
                rel_owned = absolute
                    .strip_prefix(&root)
                    .map_err(|_| {
                        EngineError::Refused(format!(
                            "sign output {:?} resolves outside the workspace",
                            out
                        ))
                    })?
                    .to_path_buf();
                &rel_owned
            } else {
                out
            };
            validate_output_path(&self.cfg, &rel.to_string_lossy(), "sign output")?;
        }
        let _content_mutation = self.workspace_mutation_lock()?;
        nostr_sign(
            &self.identity.path,
            &self.cfg.root,
            plan,
            out,
            secrets,
            cancel,
        )
    }

    pub fn watch_live(&self) -> bool {
        self.watch_live.load(Ordering::SeqCst)
    }

    pub fn start_watch(&self, sink: EventSink) -> Result<Box<dyn WatchHandle>> {
        let mut args = self.cfg.watch_args.clone();
        if flag_value(&args, "--profile").is_none()
            && let Some(profile) = self.workspace_profile()?
        {
            args.extend(["--profile".into(), profile.into()]);
        }
        if self.report.caps.serve
            && !args
                .iter()
                .any(|arg| arg == "--serve" || arg == "--port" || arg.starts_with("--port="))
        {
            args.extend(["--serve".into(), "--port".into(), "0".into()]);
        }
        // Apply the same argv checks as other custom invocations before
        // handing the watch-specific flags to its stream adapter.
        argv(&Verb::Custom {
            name: "watch".into(),
            args: args.clone(),
        })?;
        validate_watch_output_paths(&self.cfg, &args)?;
        if self.watch_live.swap(true, Ordering::SeqCst) {
            return Err(EngineError::WatchAlreadyLive);
        }
        let r: Result<Box<dyn WatchHandle>> = match self.report.watch_mode {
            WatchMode::Native => crate::watch::start(
                WatchStart {
                    bin: &self.identity.path,
                    root: &self.cfg.root,
                    args: &args,
                    handshake_timeout: self.cfg.handshake_timeout,
                    live: self.watch_live.clone(),
                },
                self.emitter.clone(),
                sink,
            )
            .map(|w| Box::new(w) as Box<dyn WatchHandle>),
            WatchMode::OneShotFallback => {
                let mut build_args = vec!["build".into()];
                let profile = flag_value(&args, "--profile");
                if let Some(profile) = profile {
                    build_args.extend(["--profile".into(), profile.into()]);
                    if let Some(input) = flag_value(&args, "--input") {
                        build_args.extend(["--input".into(), input.into()]);
                    }
                    build_args.extend(
                        args.iter()
                            .filter(|arg| matches!(arg.as_str(), "--cooklang" | "--textile"))
                            .cloned(),
                    );
                }
                fallback::start(
                    FallbackStart {
                        bin: self.identity.path.clone(),
                        root: self.cfg.root.clone(),
                        html_dir: self.cfg.html_dir.clone(),
                        build_args,
                        validate_build: {
                            let cfg = self.cfg.clone();
                            let profile_selected = profile.is_some();
                            move |args: &[String]| {
                                // Each child loads the profile again, so each spawn
                                // needs a fresh partition check.
                                if profile_selected {
                                    validate_watch_output_paths(&cfg, &args[1..])
                                } else {
                                    validate_verb_output_paths(&cfg, &Verb::Build, args)
                                }
                            }
                        },
                        interval: self.cfg.poll_interval,
                        compiler: self.identity.version.clone(),
                        live: self.watch_live.clone(),
                    },
                    self.emitter.clone(),
                    sink,
                )
                .map(|w| Box::new(w) as Box<dyn WatchHandle>)
            }
        };
        if r.is_err() {
            self.watch_live.store(false, Ordering::SeqCst);
        }
        r
    }
}

impl Engine for ProcessEngine {
    fn locate(&self) -> cv_core::Result<EngineInfo> {
        Ok(EngineInfo {
            version: self.identity.version.clone(),
            vcs_revision: Some(self.identity.vcs_revision.clone()),
            caps: self.report.caps,
        })
    }

    fn capabilities(&self) -> EngineCaps {
        self.report.caps
    }

    fn snapshot(&self) -> cv_core::Result<ArtifactSet> {
        Ok(self.disk_truth().artifacts)
    }

    fn watch(&self, sink: EventSink) -> cv_core::Result<Box<dyn WatchHandle>> {
        Ok(self.start_watch(sink)?)
    }

    fn run(&self, cmd: &Verb, sink: EventSink) -> cv_core::Result<ExitClass> {
        self.run_caused(cmd, sink, None)
    }

    fn run_caused(
        &self,
        cmd: &Verb,
        sink: EventSink,
        cause: Option<&cv_core::events::EventId>,
    ) -> cv_core::Result<ExitClass> {
        Ok(self.run_cancellable_caused(cmd, sink, &CancelToken::new(), cause, false)?)
    }

    fn run_reported(
        &self,
        cmd: &Verb,
        sink: EventSink,
        cancel: &cv_core::engine::CancelToken,
    ) -> cv_core::Result<ExitClass> {
        Ok(self.run_reported_cancellable(cmd, sink, cancel)?)
    }

    fn plan_nostr(
        &self,
        profile: &str,
        cancel: &cv_core::engine::CancelToken,
    ) -> cv_core::Result<CoreNostrSignOutput> {
        let planned = ProcessEngine::plan_nostr(self, profile, cancel)?;
        let exit = planned
            .outcome
            .class()
            .ok_or(EngineError::Abnormal(planned.outcome))?;
        Ok(CoreNostrSignOutput {
            exit,
            stdout: planned.stdout,
            stderr: planned.stderr,
        })
    }

    fn supports_nostr_signing(&self) -> bool {
        true
    }

    fn sign_nostr(
        &self,
        plan: &str,
        out: &str,
        key: &[u8],
        cancel: &cv_core::engine::CancelToken,
    ) -> cv_core::Result<CoreNostrSignOutput> {
        struct InlineSecret<'a>(&'a [u8]);
        impl crate::secrets::SecretSource for InlineSecret<'_> {
            fn nostr_key(&self) -> Result<crate::secrets::SecretKey> {
                Ok(crate::secrets::SecretKey::new(self.0.to_vec()))
            }
        }
        let rel_plan = cv_store::paths::portable_relative(plan).map_err(|e| {
            cv_core::Error::Engine(format!("sign plan is not a confined workspace path: {e}"))
        })?;
        let rel_out = cv_store::paths::portable_relative(out).map_err(|e| {
            cv_core::Error::Engine(format!("sign output is not a confined workspace path: {e}"))
        })?;
        if !rel_plan.starts_with(Path::new(".cv/publish"))
            || !rel_out.starts_with(Path::new(".cv/publish"))
        {
            return Err(EngineError::Refused(
                "sign artifacts are outside the owned publish artifact lane".into(),
            )
            .into());
        }
        let signed =
            ProcessEngine::sign_nostr(self, rel_plan, Some(rel_out), &InlineSecret(key), cancel)?;
        let exit = signed
            .outcome
            .class()
            .ok_or(EngineError::Abnormal(signed.outcome))?;
        Ok(CoreNostrSignOutput {
            exit,
            stdout: signed.stdout,
            stderr: signed.stderr,
        })
    }

    fn write_content(
        &self,
        draft: &PageDraft,
        base: Option<Fingerprint>,
    ) -> cv_core::Result<WriteOutcome> {
        if !self.report.caps.writes {
            return Err(EngineError::Refused("workspace is not writable (probe)".into()).into());
        }
        let _workspace_mutation = self.workspace_mutation_lock()?;
        Ok(crate::write::write_staged(
            &self.cfg.root,
            &draft.path,
            draft.body.as_bytes(),
            base.or(draft.base),
        )?)
    }

    fn remove_content(&self, path: &str, base: Fingerprint) -> cv_core::Result<RemoveOutcome> {
        if !self.report.caps.writes {
            return Err(EngineError::Refused("workspace is not writable (probe)".into()).into());
        }
        let _workspace_mutation = self.workspace_mutation_lock()?;
        Ok(crate::write::remove_staged(&self.cfg.root, path, base)?)
    }

    fn move_content(&self, mv: &PageMove) -> cv_core::Result<MoveOutcome> {
        if !self.report.caps.writes {
            return Err(EngineError::Refused("workspace is not writable (probe)".into()).into());
        }
        let _workspace_mutation = self.workspace_mutation_lock()?;
        Ok(crate::write::move_staged(&self.cfg.root, mv)?)
    }
}
