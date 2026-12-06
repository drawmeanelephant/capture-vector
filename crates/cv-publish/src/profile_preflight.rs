//! Profile-aware preflight preparation. This module is small on purpose:
//! Boris normalizes the named publication profile, Capture Vector preserves
//! that exact stdout as evidence, and only the typed normalized declaration
//! may select the explicit-target compilation spelling.

use crate::Result;
use crate::preflight::{profile_plan_verb, profile_verbs, publication_plan_file, verbs};
use crate::targets::TargetConfig;
use cv_contracts::profile::decode_publication_profile;
use cv_contracts::publication_plan::{PublicationPlan, decode_publication_plan};
use cv_core::engine::{CancelToken, Engine, ExitClass, Verb};
use cv_core::events::AppEvent;
use cv_core::events::engine::EngineEvent;
use cv_core::id::StableId;
use cv_store::paths::confined_file;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub(crate) struct PreparedSteps {
    pub(crate) steps: Vec<(&'static str, Verb)>,
    pub(crate) proof_target: Option<String>,
    pub(crate) blocks: Vec<String>,
    pub(crate) publication_plan: Option<PublicationPlan>,
}

/// Prepare the verb sequence for one preflight. Named profiles first ask
/// Boris itself for the normalized plan, capture that stdout as durable
/// evidence, and then use only the typed declaration to choose the
/// black-box-proven explicit-target spelling. Every expected failure is a
/// preflight block, not silent fallback to ordinary dist/watch bytes.
pub(crate) fn prepare_steps(
    root: &Path,
    engine: &dyn Engine,
    cfg: &TargetConfig,
    run: &StableId,
) -> Result<PreparedSteps> {
    if cfg.profile.is_none() {
        return Ok(PreparedSteps {
            steps: verbs(cfg, run)?,
            proof_target: None,
            blocks: Vec::new(),
            publication_plan: None,
        });
    }
    let mut blocks = Vec::new();
    let profile = cfg.profile.as_deref().expect("checked above");
    let mut prepare_error = |prefix: &str, e: &dyn std::fmt::Display| {
        blocks.push(format!("{prefix}: {e}"));
    };
    let profile_path = match confined_file(root, Path::new(profile)) {
        Ok(path) => path,
        Err(e) => {
            prepare_error("publication profile", &e);
            return Ok(PreparedSteps {
                steps: Vec::new(),
                proof_target: None,
                blocks,
                publication_plan: None,
            });
        }
    };
    let profile_bytes = match std::fs::read(&profile_path) {
        Ok(bytes) => bytes,
        Err(e) => {
            prepare_error("publication profile", &e);
            return Ok(PreparedSteps {
                steps: Vec::new(),
                proof_target: None,
                blocks,
                publication_plan: None,
            });
        }
    };
    if let Err(e) = decode_publication_profile(&profile_bytes) {
        prepare_error("publication profile", &e);
        return Ok(PreparedSteps {
            steps: Vec::new(),
            proof_target: None,
            blocks,
            publication_plan: None,
        });
    }
    let plan_verb = match profile_plan_verb(cfg, run) {
        Ok(v) => v,
        Err(e) => {
            prepare_error("publication profile", &e);
            return Ok(PreparedSteps {
                steps: Vec::new(),
                proof_target: None,
                blocks,
                publication_plan: None,
            });
        }
    };

    let expected_plan_argv = match &plan_verb {
        Verb::Custom { name, args } => std::iter::once(name.clone())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>(),
        _ => unreachable!("profile plan is a custom verb"),
    };
    let reports = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&reports);
    let sink = Box::new(move |envelope: cv_core::events::Envelope| {
        if let AppEvent::Engine(EngineEvent::VerbReported(report)) = envelope.payload {
            seen.lock().expect("report sink poisoned").push(report);
        }
    });
    let captured = match engine.run_reported(&plan_verb, sink, &CancelToken::new()) {
        Ok(ExitClass::Ok) => {
            let reports = reports.lock().expect("report sink poisoned");
            match reports.iter().rev().find(|r| r.verb == "plan") {
                Some(report) if report.argv != expected_plan_argv => Err(format!(
                    "plan: engine reported argv {:?}, not the requested normalization spelling",
                    report.argv
                )),
                Some(report) if !report.stdout.is_empty() => Ok(report.stdout.as_bytes().to_vec()),
                Some(_) => Err("plan: Boris emitted no normalized plan on stdout".to_string()),
                None => Err("plan: engine produced no reported verb evidence".to_string()),
            }
        }
        Ok(exit) => Err(format!("plan: {exit:?}")),
        Err(e) => Err(format!("plan: {e}")),
    };
    let plan_bytes = match captured {
        Ok(bytes) => bytes,
        Err(block) => {
            blocks.push(block);
            return Ok(PreparedSteps {
                steps: Vec::new(),
                proof_target: None,
                blocks,
                publication_plan: None,
            });
        }
    };
    let evidence_rel = publication_plan_file(run)?;
    let evidence_path = confined_file(root, Path::new(&evidence_rel))?;
    std::fs::write(&evidence_path, &plan_bytes)?;
    let plan = match decode_publication_plan(&plan_bytes) {
        Ok(plan) => plan,
        Err(e) => {
            prepare_error("publication plan", &e);
            return Ok(PreparedSteps {
                steps: Vec::new(),
                proof_target: None,
                blocks,
                publication_plan: None,
            });
        }
    };
    match profile_verbs(&plan, run) {
        Ok(steps) => {
            let target = plan.targets[0].name.clone();
            Ok(PreparedSteps {
                steps,
                proof_target: Some(target),
                blocks,
                publication_plan: Some(plan),
            })
        }
        Err(e) => {
            prepare_error("publication plan", &e);
            Ok(PreparedSteps {
                steps: Vec::new(),
                proof_target: None,
                blocks,
                publication_plan: None,
            })
        }
    }
}
