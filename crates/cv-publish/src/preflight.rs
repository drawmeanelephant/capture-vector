//! Preflight vocabulary. The flow itself lives on [`crate::Publisher`]:
//! build the target profile into its **own** output dir (never the
//! loopback watch build), run validate + check + ruleset against those
//! exact bytes, then seal a `PreflightGrant`.

use crate::plan::PlanFile;
use crate::targets::TargetConfig;
use crate::{PublishError, Result};
use cv_contracts::publication_plan::{PlanInputFormat, PublicationPlan};
use cv_core::engine::Verb;
use cv_core::id::StableId;
use cv_core::publish::PreflightGrant;
use cv_core::sys::Hash;
use cv_store::paths::portable_relative;
use std::path::Path;

/// Ruleset port (cv-rules implements it). Only engine-documented
/// findings may land in `blocking`; heuristics are advisory by contract.
pub trait Ruleset: Send {
    /// Identity of the ruleset configuration (`ruleset_hash`).
    fn hash(&self) -> Hash;
    fn evaluate(&self, artifacts: &PreflightArtifacts<'_>) -> RulesetVerdict;
}

/// Everything publication rules may evaluate, all produced by the same
/// preflight run and sealed before delivery.
pub struct PreflightArtifacts<'a> {
    pub site: &'a Path,
    pub files: &'a [PlanFile],
    /// Boris's own IR `graph.json` projection for this preflight, when the
    /// engine produced it. Entity identity comes from here, never from
    /// string-repairing output routes.
    pub ir_graph: Option<&'a Path>,
    /// Boris's own artifact `kind` for every committed payload path, from
    /// the proof inventory. Page-ness comes from here, never from the
    /// file extension: an `.html` content asset is opaque payload.
    pub kinds: &'a std::collections::BTreeMap<String, String>,
    pub config: &'a TargetConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulesetVerdict {
    pub blocking: Vec<String>,
    pub advisory: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PreflightRequest {
    pub config: TargetConfig,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PreflightOutcome {
    Granted {
        run: StableId,
        grant: PreflightGrant,
    },
    Blocked {
        run: StableId,
        blocks: Vec<String>,
    },
}

impl PreflightOutcome {
    pub fn run(&self) -> &StableId {
        match self {
            Self::Granted { run, .. } | Self::Blocked { run, .. } => run,
        }
    }
}

/// Project-relative workspace for one run.
pub fn run_dir(run: &StableId) -> Result<String> {
    if run.0.contains('/') || portable_relative(&run.0).is_err() {
        return Err(PublishError::Refused("invalid publish run ID".into()));
    }
    Ok(format!(".cv/publish/{}", run.0))
}

pub fn site_dir(run: &StableId) -> Result<String> {
    Ok(format!("{}/site", run_dir(run)?))
}

pub fn ir_dir(run: &StableId) -> Result<String> {
    Ok(format!("{}/ir", run_dir(run)?))
}

pub fn graph_file(run: &StableId) -> Result<String> {
    Ok(format!("{}/graph.json", ir_dir(run)?))
}

/// Normalized Boris publication-plan evidence captured for one profile run.
pub fn publication_plan_file(run: &StableId) -> Result<String> {
    Ok(format!("{}/publication-plan.json", run_dir(run)?))
}

pub fn nostr_plan_file(run: &StableId) -> Result<String> {
    Ok(format!("{}/nostr-plan.json", run_dir(run)?))
}

pub fn nostr_bundle_file(run: &StableId) -> Result<String> {
    Ok(format!("{}/nostr-bundle.json", run_dir(run)?))
}

pub fn nostr_report_file(run: &StableId) -> Result<String> {
    Ok(format!("{}/nostr-publish-report.json", run_dir(run)?))
}

/// The read-only native Nostr plan verb. It has no secret and names only the
/// publication profile; the artifact bytes are Boris's exact stdout.
pub fn nostr_plan_verb(cfg: &TargetConfig) -> Result<Verb> {
    let profile = cfg.profile.as_deref().ok_or_else(|| {
        PublishError::Refused("Nostr preflight needs a publication profile".into())
    })?;
    validate_profile_selector(profile)?;
    Ok(custom("nostr", strings(&["plan", "--profile", profile])))
}

fn custom(name: &str, args: Vec<String>) -> Verb {
    Verb::Custom {
        name: name.into(),
        args,
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// The engine verbs preflight issues, in order. Argv is mapped by
/// cv-engine; nothing here carries a secret.
///
/// Static-dist is explicitly Boris's synthetic `default` HTML target:
/// `build --html-dir SITE` and `validate --html-dir SITE` name the same
/// target configuration, so validation, proof artifacts and the seal all
/// describe the bytes actually built. Named profiles use
/// [`profile_plan_verb`] plus [`profile_verbs`]: the `plan` declaration is
/// normalized by Boris first, then the proven explicit-target seam compiles
/// into this run's private site. The refused `--profile … --html-dir` and
/// `--profile … --target` spellings are never constructed here.
pub fn verbs(cfg: &TargetConfig, run: &StableId) -> Result<Vec<(&'static str, Verb)>> {
    if cfg.profile.is_some() {
        return Err(PublishError::Refused(
            "publication-profile preflight needs a normalized plan; use profile_verbs".into(),
        ));
    }
    let site = site_dir(run)?;
    let ir = ir_dir(run)?;
    Ok(vec![
        ("build", custom("build", strings(&["--html-dir", &site]))),
        (
            "validate",
            custom("validate", strings(&["--html-dir", &site])),
        ),
        ("check", custom("check", strings(&[]))),
        // Boris's own deploy verdict is authoritative: `failed` check rows
        // can carry warnings Boris does not treat as deploy-blocking, so the
        // verdict comes from verify's exit evidence, never reimplemented.
        (
            "proof-verify",
            custom("proof", strings(&["verify", "--html-dir", &site])),
        ),
        ("ir", custom("build", strings(&["--out", &ir]))),
    ])
}

/// Root-profile validation for this lane. Boris resolves profile-mode path
/// overrides relative to the profile's own workspace, so a nested profile
/// would redirect `.cv/publish/...` beneath that directory rather than the
/// open project. That is a different authority boundary; refuse it instead
/// of guessing at path rebasing Boris does not document.
pub fn validate_profile_selector(profile: &str) -> Result<()> {
    if profile.contains('/') || portable_relative(profile).is_err() {
        return Err(PublishError::Refused(format!(
            "publication profile {profile:?} must be a workspace-root file"
        )));
    }
    Ok(())
}

/// The Boris normalization step for a named profile. `--html-dir` is the
/// documented single-target output override; the emitted declaration is
/// evidence and the only source of compilation inputs below.
pub fn profile_plan_verb(cfg: &TargetConfig, run: &StableId) -> Result<Verb> {
    let profile = cfg.profile.as_deref().ok_or_else(|| {
        PublishError::Refused("profile plan requested without a publication profile".into())
    })?;
    validate_profile_selector(profile)?;
    let site = site_dir(run)?;
    Ok(custom(
        "plan",
        strings(&["--profile", profile, "--html-dir", &site]),
    ))
}

fn unsupported_plan(reason: impl Into<String>) -> PublishError {
    PublishError::Refused(format!(
        "publication plan is outside the proven explicit-target seam: {}",
        reason.into()
    ))
}

/// The one plan target this lane can compile without reimplementing Boris.
/// Every refusal names the normalized declaration field Boris emitted. In
/// particular, output must already be this run's private site; a plan naming
/// ordinary `dist` or a watch output can never be sealed as profile evidence.
pub fn proven_profile_target<'a>(
    plan: &'a PublicationPlan,
    run: &StableId,
) -> Result<&'a cv_contracts::publication_plan::PlanTarget> {
    let site = site_dir(run)?;
    if plan.input_format != PlanInputFormat::Markdown {
        return Err(unsupported_plan(format!(
            "input_format {:?} has no pinned explicit-target preflight evidence",
            plan.input_format
        )));
    }
    let nostr_enabled = plan.nostr.as_ref().is_some_and(|n| n.enabled);
    if plan.publication.is_some() && !nostr_enabled {
        return Err(unsupported_plan(
            "publication metadata is present without enabled Nostr metadata",
        ));
    }
    if plan.nostr.is_some() && !nostr_enabled {
        return Err(unsupported_plan("nostr metadata is present but disabled"));
    }
    if plan.editions.ir.is_some() || plan.editions.rag.is_some() || plan.editions.context.is_some()
    {
        return Err(unsupported_plan("machine editions are present"));
    }
    if plan.targets.len() != 1 {
        return Err(unsupported_plan(format!(
            "{} HTML targets are declared",
            plan.targets.len()
        )));
    }
    let target = &plan.targets[0];
    if target.output != site {
        return Err(unsupported_plan(format!(
            "target {} output {:?} is not the private run site {site:?}",
            target.name, target.output
        )));
    }
    let projections = &target.projections;
    if !projections.html
        || projections.sitemap.is_some()
        || projections.rss.is_some()
        || projections.llms.is_some()
        || projections.static_files.is_some()
    {
        return Err(unsupported_plan(
            "target projections beyond HTML are present",
        ));
    }
    if !target.layout_rules.is_empty() {
        return Err(unsupported_plan("layout_rules are present"));
    }
    if target.layout.is_some() {
        return Err(unsupported_plan(
            "layout is present instead of the proven theme spelling",
        ));
    }
    if target.theme.is_none() {
        return Err(unsupported_plan("theme is absent"));
    }
    Ok(target)
}

/// Explicit compilation/validation verbs for a normalized plan already
/// emitted by Boris. This is a mechanical encoding of typed plan fields;
/// Boris remains the compiler and validator.
pub fn profile_verbs(plan: &PublicationPlan, run: &StableId) -> Result<Vec<(&'static str, Verb)>> {
    let target = proven_profile_target(plan, run)?;
    let site = site_dir(run)?;
    let ir = ir_dir(run)?;
    let theme = target.theme.as_deref().expect("proven target has theme");
    let selected = format!("{}={site}", target.name);
    let input = plan.input.as_str();
    Ok(vec![
        (
            "build",
            custom(
                "build",
                strings(&["--input", input, "--target", &selected, "--theme", theme]),
            ),
        ),
        (
            "validate",
            custom(
                "validate",
                strings(&["--input", input, "--target", &selected, "--theme", theme]),
            ),
        ),
        ("check", custom("check", strings(&["--input", input]))),
        (
            "proof-verify",
            custom("proof", strings(&["verify", "--html-dir", &site])),
        ),
        (
            "ir",
            custom("build", strings(&["--out", &ir, "--input", input])),
        ),
    ])
}
