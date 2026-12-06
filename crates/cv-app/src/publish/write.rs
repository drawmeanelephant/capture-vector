//! The publish verbs over the workspace ledger. Each verb opens the
//! `cv_publish` publisher for its own duration, so the ledger's writer
//! lock is held only while a verb runs, and drops it before returning.
//! Copy-to-folder is the only delivery wired; every other target is
//! unconfigured at this layer.

use cv_core::engine::Engine;
use cv_core::engine::ExportKind;
use cv_core::id::StableId;
use cv_core::publish::{RunState, RunStatus};
use cv_core::rules::{ArtifactKind, AuthorityTier, CheckStatus};
use cv_core::sys::{Clock, Hash, IdGen};
use cv_model::modules::publish::{Done, Observed};
use cv_publish::adapters::{COPY_TO_FOLDER, CopyToFolder, NOSTR_NIP23, NostrArtifactChain};
use cv_publish::preflight::PreflightArtifacts;
use cv_publish::secrets::{Secret, SecretBackend};
use cv_publish::{
    Observation, PreflightOutcome, PreflightRequest, PublishError, Publisher, Ruleset,
    RulesetVerdict, Target, TargetConfig,
};
use std::path::Path;

/// Who the ledger records as approving, discarding and reconciling.
pub const ACTOR: &str = "local";
/// Project-relative folder a static-dist run is copied into.
pub const STATIC_DIST_FOLDER: &str = "publish/static-dist";
/// A folder copy has no host; an empty base URL is explicit rather than
/// a fictional localhost deployment.
const LOCAL_BASE_URL: &str = "";

/// The configuration a new preflight for `target` seals, if its delivery
/// is wired.
pub fn delivery_config(target: Target) -> Option<TargetConfig> {
    match target {
        Target::StaticDist => Some(TargetConfig::default_html(
            target,
            LOCAL_BASE_URL,
            COPY_TO_FOLDER,
            STATIC_DIST_FOLDER,
        )),
        Target::GithubPages | Target::StandardSite => None,
        Target::NostrNip23 => Some(TargetConfig::new(
            target,
            "boris.json",
            "",
            NOSTR_NIP23,
            "configured relays",
        )),
    }
}

/// Exact prerequisite missing for one target in this workspace. This check
/// reads only public configuration and capability metadata; it never reads a
/// keychain secret merely to decide whether a command is enabled.
pub fn delivery_prerequisite(
    root: &Path,
    engine: &dyn Engine,
    secrets: &dyn SecretBackend,
    target: Target,
) -> Option<String> {
    if target != Target::NostrNip23 {
        return delivery_config(target)
            .is_none()
            .then(|| format!("{} delivery is not wired yet", target.label()));
    }
    let profile = root.join("boris.json");
    let bytes = match std::fs::read(&profile) {
        Ok(bytes) => bytes,
        Err(e) => return Some(format!("publication profile boris.json is unreadable: {e}")),
    };
    let profile = match cv_contracts::profile::decode_publication_profile(&bytes) {
        Ok(profile) => profile,
        Err(e) => return Some(format!("publication profile boris.json is invalid: {e}")),
    };
    let Some(nostr) = profile.nostr.as_ref().filter(|n| n.enabled) else {
        return Some("publication profile boris.json does not enable Nostr".into());
    };
    if nostr.pubkey.as_deref().is_none_or(|p| p.trim().is_empty()) {
        return Some(
            "publication profile boris.json does not configure a Nostr author pubkey".into(),
        );
    }
    if nostr.articles.is_empty() {
        return Some(
            "publication profile boris.json does not configure a Nostr article allowlist".into(),
        );
    }
    if nostr.relays.is_empty() {
        return Some(
            "publication profile boris.json does not configure Nostr relay endpoints".into(),
        );
    }
    if !engine.supports_nostr_signing() {
        return Some("engine does not support stdin-secret Nostr signing".into());
    }
    if !secrets.backend_available() {
        return Some("OS keychain secret backend is unavailable".into());
    }
    None
}

/// The shipped Audit packs over the sealed HTML. Blocking findings are
/// labelled with their Audit row key so the run can reveal them there;
/// the tier alone decides which side a finding lands on.
pub struct AuditRules(cv_rules::Ruleset);

impl AuditRules {
    pub fn shipped() -> Self {
        Self(cv_rules::Ruleset::v1())
    }
}

impl Ruleset for AuditRules {
    fn hash(&self) -> Hash {
        self.0.hash()
    }
    fn evaluate(&self, artifacts: &PreflightArtifacts<'_>) -> RulesetVerdict {
        let mut set = cv_rules::ArtifactSet::builder();
        if !artifacts.config.deploy.base_url.is_empty() {
            set = set.deploy(artifacts.config.deploy.clone());
        }
        let mut unreadable = Vec::new();
        let mut ir = None;
        if let Some(path) = artifacts.ir_graph {
            match std::fs::read(path)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    cv_rules::IrGraph::from_json("ir/graph.json", &b).map_err(|e| e.to_string())
                }) {
                Ok(g) => ir = Some(g),
                Err(e) => unreadable.push(format!("ir/graph.json: {e}")),
            }
        }
        if let Some(g) = ir {
            set = set.ir(g.clone());
            for f in artifacts.files.iter().filter(|f| {
                artifacts
                    .kinds
                    .get(&f.path)
                    .is_some_and(|k| k == "html-page")
            }) {
                let entity = g
                    .nodes
                    .iter()
                    .find(|n| f.path == format!("{}.html", n.id))
                    .map(|n| n.id.as_str());
                match std::fs::read(artifacts.site.join(&f.path))
                    .map_err(|e| e.to_string())
                    .and_then(|b| {
                        cv_rules::HtmlPage::parse(entity, &f.path, &b).map_err(|e| e.to_string())
                    }) {
                    Ok(p) => set = set.page(p),
                    Err(e) => unreadable.push(format!("{}: {e}", f.path)),
                }
            }
        } else {
            set = set.missing(ArtifactKind::Ir);
            for f in artifacts
                .files
                .iter()
                .filter(|f| cv_publish::publisher::is_html_page(f.kind.as_deref()))
            {
                match std::fs::read(artifacts.site.join(&f.path))
                    .map_err(|e| e.to_string())
                    .and_then(|b| {
                        cv_rules::HtmlPage::parse(None, &f.path, &b).map_err(|e| e.to_string())
                    }) {
                    Ok(p) => set = set.page(p),
                    Err(e) => unreadable.push(format!("{}: {e}", f.path)),
                }
            }
        }

        let export_kind = |k: ExportKind| match k {
            ExportKind::Sitemap => Some(ArtifactKind::Sitemap),
            ExportKind::Rss => Some(ArtifactKind::Rss),
            ExportKind::Llms => Some(ArtifactKind::Llms),
            ExportKind::Context => Some(ArtifactKind::ContextBundle),
            ExportKind::Rag => Some(ArtifactKind::Rag),
            ExportKind::Out => None,
        };
        let parse_export = |kind: ArtifactKind, path: &str, bytes: &[u8]| match kind {
            ArtifactKind::Sitemap => cv_rules::Export::sitemap_xml(path, bytes),
            ArtifactKind::Rss => cv_rules::Export::rss_xml(path, bytes),
            ArtifactKind::Llms => cv_rules::Export::llms_txt(path, bytes),
            ArtifactKind::Rag => cv_rules::Export::rag_catalog_jsonl(path, bytes),
            ArtifactKind::ContextBundle => cv_rules::Export::context_bundle_jsonl(path, bytes),
            ArtifactKind::Ir | ArtifactKind::Html | ArtifactKind::RobotsTxt => unreachable!(),
        };
        for (engine_kind, declared) in &artifacts.config.exports {
            let Some(kind) = export_kind(*engine_kind) else {
                continue;
            };
            let rel = if declared.ends_with('/') {
                format!("{declared}catalog.jsonl")
            } else {
                declared.clone()
            };
            match std::fs::read(artifacts.site.join(&rel)) {
                Ok(bytes) => match parse_export(kind, &rel, &bytes) {
                    Ok(e) => set = set.export(e),
                    Err(_) => set = set.missing(kind),
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => set = set.not_emitted(kind),
                Err(_) => set = set.missing(kind),
            }
        }
        match std::fs::read(artifacts.site.join("robots.txt")) {
            Ok(bytes) => match cv_rules::Export::robots_txt("robots.txt", &bytes) {
                Ok(e) => set = set.export(e),
                Err(_) => set = set.missing(ArtifactKind::RobotsTxt),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                set = set.not_emitted(ArtifactKind::RobotsTxt)
            }
            Err(_) => set = set.missing(ArtifactKind::RobotsTxt),
        }

        let report = cv_rules::eval(&set.build(), &self.0);
        let mut v = RulesetVerdict::default();
        for af in report
            .findings
            .iter()
            .filter(|f| f.finding.status == CheckStatus::Failed)
        {
            if af.blocks_publish() {
                v.blocking
                    .push(cv_model::modules::audit::key_id(&af.finding.key));
            } else {
                v.advisory.push(format!(
                    "{} on {} · {}",
                    af.finding.code,
                    af.finding.subject.stable.0,
                    tier(af.finding.tier)
                ));
            }
        }
        v.advisory
            .extend(unreadable.into_iter().map(|e| format!("not audited: {e}")));
        v
    }
}

fn tier(t: AuthorityTier) -> &'static str {
    match t {
        AuthorityTier::NormativeSpec => "normative spec",
        AuthorityTier::EngineDocumented => "engine documented",
        AuthorityTier::Heuristic => "heuristic",
    }
}

/// OS keychain backend for publish secrets. The keyring value is copied
/// directly into cv-publish's zeroizing `Secret`; the intermediate platform
/// string is wiped before return. It is never placed in argv or the process
/// environment, and it is never written to `.cv` or UI state.
pub struct KeyringSecrets;

impl SecretBackend for KeyringSecrets {
    fn backend_available(&self) -> bool {
        static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            let probe = format!("capture-vector-backend-probe-{}", std::process::id());
            let Ok(entry) = keyring::Entry::new("capture-vector", &probe) else {
                return false;
            };
            match entry.get_password() {
                Ok(mut value) => {
                    use zeroize::Zeroize;
                    value.zeroize();
                    true
                }
                Err(
                    keyring::Error::NoEntry
                    | keyring::Error::BadEncoding(_)
                    | keyring::Error::Ambiguous(_),
                ) => true,
                Err(_) => false,
            }
        })
    }

    fn get(&self, name: &str) -> cv_publish::Result<Secret> {
        let entry = keyring::Entry::new("capture-vector", name)
            .map_err(|e| cv_publish::PublishError::Secret(format!("keychain item {name}: {e}")))?;
        let mut value = entry
            .get_password()
            .map_err(|e| cv_publish::PublishError::Secret(format!("keychain item {name}: {e}")))?;
        let secret = Secret::new(value.clone());
        use zeroize::Zeroize;
        value.zeroize();
        Ok(secret)
    }
}

/// What the writable port publishes with.
pub struct Writer {
    pub engine: Box<dyn Engine>,
    pub rules: Box<dyn Ruleset>,
    pub clock: Box<dyn Clock>,
    pub ids: Box<dyn IdGen>,
    pub secrets: Box<dyn SecretBackend>,
}

fn why(e: PublishError) -> String {
    match e {
        PublishError::Refused(s) => s,
        e => e.to_string(),
    }
}

fn status_label(s: &RunState) -> &'static str {
    match s {
        RunState::Dispatching => "dispatching",
        RunState::Submitted => "submitted",
        RunState::Unknown => "unknown: reconcile before publishing again",
        RunState::Complete(RunStatus::Complete) => "complete",
        RunState::Complete(RunStatus::Partial) => "partial",
        RunState::Complete(RunStatus::Failed) => "failed",
        RunState::Complete(RunStatus::Incomplete) => "incomplete",
    }
}

fn open<'a>(
    root: &Path,
    engine: &'a dyn Engine,
    clock: &'a dyn Clock,
    secrets: &'a dyn SecretBackend,
) -> Result<Publisher<'a>, String> {
    Publisher::open(root, engine, clock, secrets)
        .map(|p| p.with_adapter(CopyToFolder::new(root)))
        .map(|p| p.with_adapter(NostrArtifactChain))
        .map_err(why)
}

impl Writer {
    fn open(&self, root: &Path) -> Result<Publisher<'_>, String> {
        open(root, &*self.engine, &*self.clock, &*self.secrets)
    }

    pub fn preflight(&mut self, root: &Path, target: &str) -> Result<Done, String> {
        let t = Target::from_id(target).ok_or_else(|| format!("no target {target}"))?;
        let config = delivery_config(t).ok_or_else(|| format!("{} has no delivery", t.label()))?;
        let Self {
            engine,
            rules,
            clock,
            ids,
            secrets,
        } = self;
        let out = open(root, &**engine, &**clock, &**secrets)?
            .preflight(&PreflightRequest { config }, &**rules, &mut **ids)
            .map_err(why)?;
        Ok(match out {
            PreflightOutcome::Granted { run, .. } => Done {
                status: format!("Publish preflight sealed {}; approve it to publish", run.0),
                run: run.0,
            },
            PreflightOutcome::Blocked { run, blocks } => Done {
                status: format!(
                    "Publish preflight blocked {}: {} blocking finding(s); inspect the run",
                    run.0,
                    blocks.len()
                ),
                run: run.0,
            },
        })
    }

    pub fn approve(&self, root: &Path, run: &str) -> Result<Done, String> {
        let id = StableId(run.into());
        self.open(root)?.approve(&id, ACTOR).map_err(why)?;
        Ok(Done {
            run: run.into(),
            status: format!("approved {run} by {ACTOR}; not dispatched yet"),
        })
    }

    /// Delivers with the app's built-in delivery configuration, never the
    /// journal's stored copy: a cloned or forged `.cv` carries internally
    /// consistent evidence, so the journal can vouch for nothing. The
    /// publisher re-derives every seal — a foreign target configuration
    /// mismatches this config and breaks the seal before any contact.
    pub fn dispatch(&self, root: &Path, run: &str) -> Result<Done, String> {
        let id = StableId(run.into());
        let mut p = self.open(root)?;
        let target = p
            .run(&id)
            .map(|v| v.target.clone())
            .ok_or_else(|| format!("unknown run {run}"))?;
        let target =
            Target::from_id(&target).ok_or_else(|| format!("unknown publish target {target:?}"))?;
        let cfg =
            delivery_config(target).ok_or_else(|| format!("{} has no delivery", target.label()))?;
        let state = p.publish(&id, &cfg, &*self.rules).map_err(why)?;
        Ok(Done {
            run: run.into(),
            status: format!("dispatched {run}: {}", status_label(&state)),
        })
    }

    pub fn reconcile(&self, root: &Path, run: &str, how: Observed) -> Result<Done, String> {
        let id = StableId(run.into());
        let mut p = self.open(root)?;
        let obs = match how {
            Observed::Probe => {
                let state = p
                    .reconcile_by_probe(&id)
                    .map_err(why)?
                    .ok_or("this delivery has no read-only probe; record what you observed")?;
                return Ok(Done {
                    run: run.into(),
                    status: format!("reconciled {run} by probe: {}", status_label(&state)),
                });
            }
            Observed::Complete => Observation::Delivered(RunStatus::Complete),
            Observed::Partial => Observation::Delivered(RunStatus::Partial),
            Observed::NotDelivered => Observation::NotDelivered,
        };
        let state = p.reconcile(&id, obs, ACTOR).map_err(why)?;
        Ok(Done {
            run: run.into(),
            status: format!("reconciled {run} by {ACTOR}: {}", status_label(&state)),
        })
    }

    pub fn discard(&self, root: &Path, run: &str) -> Result<Done, String> {
        let id = StableId(run.into());
        self.open(root)?.discard(&id, ACTOR).map_err(why)?;
        Ok(Done {
            run: run.into(),
            status: format!("discarded the grant of {run}; nothing was delivered"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_model::modules::audit::{CONTENT_AUDIT_PACK, parse_key_id};

    fn one_failing_rule(tier: &str) -> AuditRules {
        let pack = cv_rules::RulePack::from_toml(&format!(
            r#"
[pack]
id = "gate"
version = 1
description = "t"
[[rule]]
id = "GATE-H2"
severity = "Error"
tier = "{tier}"
archetypes = ["Any"]
remediation = "r"
check = {{ Exists = {{ artifact = "Html", selector = {{ Html = "h2" }} }} }}
[rule.citation]
source = "s"
url = "https://example.org/"
frozen_quote = "q"
captured = "2026-11-23"
"#
        ))
        .unwrap();
        AuditRules(cv_rules::Ruleset::new(vec![pack]).unwrap())
    }

    fn html_kinds(
        files: &[cv_publish::plan::PlanFile],
    ) -> std::collections::BTreeMap<String, String> {
        files
            .iter()
            .filter(|f| f.path.ends_with(".html"))
            .map(|f| (f.path.clone(), "html-page".to_string()))
            .collect()
    }

    fn verdict(rules: &AuditRules) -> RulesetVerdict {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("index.html"), "<h1>t</h1>").unwrap();
        let ir = d.path().join("ir");
        std::fs::create_dir(&ir).unwrap();
        std::fs::write(
            ir.join("graph.json"),
            cv_fixtures::ir_capture("happy").file("graph.json"),
        )
        .unwrap();
        let files = cv_publish::plan::inventory(d.path()).unwrap();
        let kinds = html_kinds(&files);
        rules.evaluate(&PreflightArtifacts {
            site: d.path(),
            files: &files,
            kinds: &kinds,
            ir_graph: Some(ir.join("graph.json").as_path()),
            config: &delivery_config(Target::StaticDist).unwrap(),
        })
    }

    #[test]
    fn blocking_findings_are_labelled_with_their_audit_row_key() {
        let v = verdict(&one_failing_rule("NormativeSpec"));
        assert_eq!(v.blocking.len(), 1, "{v:?}");
        let (code, subject) = parse_key_id(&v.blocking[0]).expect("an Audit key");
        assert_eq!((code, subject), ("GATE-H2", "index"));
        assert!(v.advisory.is_empty());
    }

    #[test]
    fn heuristic_findings_are_advisory_only() {
        let v = verdict(&one_failing_rule("Heuristic"));
        assert!(v.blocking.is_empty(), "{v:?}");
        assert_eq!(v.advisory, ["GATE-H2 on index · heuristic"]);
    }

    #[test]
    fn content_audit_evidence_is_not_a_preflight_rule_pack() {
        let rules = AuditRules::shipped();
        assert!(
            rules
                .0
                .packs()
                .iter()
                .all(|p| p.meta.id != CONTENT_AUDIT_PACK),
            "decoded evidence enters the Audit mailbox only; preflight must not evaluate it"
        );
    }

    #[test]
    fn publication_preflight_evaluates_target_rules_against_the_deploy_contract() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("index.html"), "<h1>t</h1>").unwrap();
        let files = cv_publish::plan::inventory(d.path()).unwrap();
        let static_dist = delivery_config(Target::StaticDist).unwrap();
        let kinds = html_kinds(&files);
        let v = AuditRules::shipped().evaluate(&PreflightArtifacts {
            site: d.path(),
            files: &files,
            kinds: &kinds,
            ir_graph: None,
            config: &static_dist,
        });
        assert!(
            !v.blocking.iter().any(|b| b.starts_with("TGT-ROBOTS-TXT|")),
            "unhosted static-dist must not invent a robots requirement: {v:?}"
        );
        let hosted = TargetConfig::default_html(
            Target::GithubPages,
            "https://example.test/",
            COPY_TO_FOLDER,
            "deployed",
        );
        let v = AuditRules::shipped().evaluate(&PreflightArtifacts {
            site: d.path(),
            files: &files,
            kinds: &kinds,
            ir_graph: None,
            config: &hosted,
        });
        assert!(
            v.blocking.iter().any(|b| b.starts_with("TGT-ROBOTS-TXT|")),
            "missing robots.txt must reach the blocking target rule for a hosted profile: {v:?}"
        );
    }

    #[test]
    fn static_dist_and_the_nostr_artifact_chain_have_wired_delivery() {
        for t in cv_publish::registry() {
            let c = delivery_config(t);
            assert_eq!(
                c.is_some(),
                t == Target::StaticDist || t == Target::NostrNip23,
                "{t:?}"
            );
        }
        let c = delivery_config(Target::StaticDist).unwrap();
        assert_eq!(
            (c.adapter.as_str(), c.destination.as_str()),
            (COPY_TO_FOLDER, STATIC_DIST_FOLDER)
        );
    }

    #[test]
    fn nostr_enablement_requires_profile_contract_fields_and_a_real_secret_backend() {
        let d = tempfile::tempdir().unwrap();
        let profile = d.path().join("boris.json");
        std::fs::write(
            &profile,
            br#"{"format":"boris-publication-profile","schema_version":1,"nostr":{"enabled":true}}"#,
        )
        .unwrap();
        let w = crate::publish::scene::writer(d.path());
        let missing =
            super::delivery_prerequisite(d.path(), &*w.engine, &*w.secrets, Target::NostrNip23)
                .expect("enabled-only profile must not enable Nostr");
        assert!(missing.contains("author pubkey"), "{missing}");

        std::fs::write(
            &profile,
            br#"{"format":"boris-publication-profile","schema_version":1,"nostr":{"enabled":true,"pubkey":"0123456789abcdef","articles":["posts"],"relays":["wss://relay.example.test"]}}"#,
        )
        .unwrap();
        let missing =
            super::delivery_prerequisite(d.path(), &*w.engine, &*w.secrets, Target::NostrNip23)
                .expect("NoSecrets must not enable a secret-backed target");
        assert!(missing.contains("OS keychain secret backend"), "{missing}");
    }
}
