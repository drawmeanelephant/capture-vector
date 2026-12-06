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

fn valid_nostr_pubkey(value: &str) -> bool {
    if value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return true;
    }
    valid_npub(value)
}

fn bech32_polymod(values: &[u8]) -> u32 {
    const GEN: [u32; 5] = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
    let mut chk = 1u32;
    for &v in values {
        let top = chk >> 25;
        chk = ((chk & 0x1ffffff) << 5) ^ u32::from(v);
        for (i, g) in GEN.into_iter().enumerate() {
            if ((top >> i) & 1) == 1 {
                chk ^= g;
            }
        }
    }
    chk
}

fn valid_npub(value: &str) -> bool {
    const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    let Some(sep) = value.find('1') else {
        return false;
    };
    if &value[..sep] != "npub" {
        return false;
    }
    let data = &value[sep + 1..];
    if data.len() < 6 || data.len() > 100 {
        return false;
    }
    let mut check = Vec::with_capacity(9 + data.len());
    for b in b"npub" {
        check.push(b >> 5);
    }
    check.push(0);
    for b in b"npub" {
        check.push(b & 0x1f);
    }
    let mut values = Vec::with_capacity(data.len());
    for b in data.bytes() {
        let Some(v) = CHARSET.iter().position(|c| *c == b) else {
            return false;
        };
        values.push(v as u8);
        check.push(v as u8);
    }
    if bech32_polymod(&check) != 1 {
        return false;
    }
    let payload = &values[..data.len() - 6];
    let mut acc = 0u32;
    let mut bits = 0u32;
    let mut out_len = 0usize;
    for &v in payload {
        acc = (acc << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            if out_len == 32 {
                return false;
            }
            out_len += 1;
        }
    }
    if bits != 0 && (acc & ((1u32 << bits) - 1)) != 0 {
        return false;
    }
    out_len == 32
}

fn valid_nostr_article_id(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 255
        || value.starts_with('/')
        || value.ends_with(['/', '\\'])
        || value.contains('\\')
    {
        return false;
    }
    let mut segments = value.split('/').peekable();
    while let Some(segment) = segments.next() {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        if segments.peek().is_none()
            && (segment.ends_with(".textile")
                || segment.ends_with(".cook")
                || segment.ends_with(".mdx")
                || segment.ends_with(".md"))
        {
            return false;
        }
        if segment
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '#' | '?' | '%'))
        {
            return false;
        }
    }
    true
}

fn normalize_nostr_relay(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let (secure, prefix_len) = if lower.starts_with("wss://") {
        (true, 6)
    } else if lower.starts_with("ws://") {
        (false, 5)
    } else {
        return None;
    };
    let rest = &raw[prefix_len..];
    if rest.is_empty()
        || rest.contains(['@', '?', '#'])
        || rest.bytes().any(|b| b <= 0x20 || b == 0x7f)
    {
        return None;
    }
    let path_start = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..path_start];
    let path = &rest[path_start..];
    if authority.is_empty() || path.contains("//") || path.contains("..") {
        return None;
    }
    let mut host = authority;
    let mut port = None;
    if let Some(colon) = authority.rfind(':') {
        let closing = authority.find(']').unwrap_or(0);
        let in_ipv6 = authority.starts_with('[') && colon < closing;
        if !in_ipv6 {
            host = &authority[..colon];
            let digits = &authority[colon + 1..];
            if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let value = digits.parse::<u32>().ok()?;
            if value == 0 || value > 65535 {
                return None;
            }
            port = Some(value as u16);
        }
    }
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'[' | b']' | b':'))
    {
        return None;
    }
    if !secure && !host.eq_ignore_ascii_case("localhost") && host != "127.0.0.1" && host != "[::1]"
    {
        return None;
    }
    let default_port = if secure { 443 } else { 80 };
    let mut normalized = String::from(if secure { "wss://" } else { "ws://" });
    normalized.extend(host.bytes().map(|b| b.to_ascii_lowercase() as char));
    if let Some(port) = port.filter(|p| *p != default_port) {
        normalized.push(':');
        normalized.push_str(&port.to_string());
    }
    if path.len() > 1 {
        normalized.push_str(path);
    }
    Some(normalized)
}

#[cfg(test)]
fn valid_nostr_relay(raw: &str) -> bool {
    normalize_nostr_relay(raw).is_some()
}

fn normalized_nostr_relays(relays: &[String]) -> Option<Vec<String>> {
    if relays.is_empty() || relays.len() > 32 {
        return None;
    }
    let mut normalized = relays
        .iter()
        .map(|r| normalize_nostr_relay(r))
        .collect::<Option<Vec<_>>>()?;
    normalized.sort();
    if normalized.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    Some(normalized)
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
    if profile.publication.is_none() {
        return Some(
            "publication profile boris.json enables Nostr without a publication location".into(),
        );
    }
    if nostr
        .pubkey
        .as_deref()
        .is_none_or(|p| !valid_nostr_pubkey(p))
    {
        return Some(
            "publication profile boris.json does not configure a valid Nostr author pubkey".into(),
        );
    }
    if nostr.articles.is_empty()
        || nostr.articles.len() > 256
        || nostr.articles.iter().any(|a| !valid_nostr_article_id(a))
        || nostr
            .articles
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != nostr.articles.len()
    {
        return Some(
            "publication profile boris.json does not configure a valid Nostr article allowlist"
                .into(),
        );
    }
    let Some(relays) = normalized_nostr_relays(&nostr.relays) else {
        return Some(
            "publication profile boris.json does not configure valid Nostr relay endpoints".into(),
        );
    };
    if nostr
        .timeout_ms
        .is_some_and(|timeout| !(100..=60_000).contains(&timeout))
        || nostr.retries.is_some_and(|retries| retries > 5)
    {
        return Some(
            "publication profile boris.json does not configure a valid Nostr relay budget".into(),
        );
    }
    if let Some(auth) = nostr.auth.as_ref() {
        let valid_auth = auth.mode == "nip42"
            && normalized_nostr_relays(&auth.relays).is_some_and(|auth_relays| {
                auth_relays
                    .iter()
                    .all(|r| r.len() <= 1024 && relays.contains(r))
            });
        if !valid_auth {
            return Some(
                "publication profile boris.json does not configure valid Nostr auth relays".into(),
            );
        }
        return Some("NIP-42 Nostr auth is not supported by this artifact chain".into());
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

#[cfg(target_os = "linux")]
fn platform_secret_backend_available() -> bool {
    use dbus::blocking::Connection;
    let Ok(connection) = Connection::new_session() else {
        return false;
    };
    let proxy = connection.with_proxy(
        "org.freedesktop.DBus",
        "/",
        std::time::Duration::from_millis(250),
    );
    let owned = proxy
        .method_call::<(bool,), _, _, _>(
            "org.freedesktop.DBus",
            "NameHasOwner",
            ("org.freedesktop.secrets",),
        )
        .map(|(owned,)| owned)
        .unwrap_or(false);
    if owned {
        return true;
    }
    proxy
        .method_call::<(Vec<String>,), _, _, _>("org.freedesktop.DBus", "ListActivatableNames", ())
        .map(|(names,)| names.iter().any(|name| name == "org.freedesktop.secrets"))
        .unwrap_or(false)
}

#[cfg(any(target_os = "macos", windows))]
fn platform_secret_backend_available() -> bool {
    true
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn platform_secret_backend_available() -> bool {
    false
}

/// OS keychain backend for publish secrets. The keyring value is copied
/// directly into cv-publish's zeroizing `Secret`; the intermediate platform
/// string is wiped before return. It is never placed in argv or the process
/// environment, and it is never written to `.cv` or UI state.
pub struct KeyringSecrets;

impl SecretBackend for KeyringSecrets {
    fn backend_available(&self) -> bool {
        platform_secret_backend_available()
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
    fn nostr_pubkeys_and_relays_use_the_boris_contract_shape() {
        assert!(valid_nostr_pubkey(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ));
        assert!(valid_nostr_pubkey(
            "npub1mlcawle2vuw97dscxundkg6phev0atsa5t0vakzrys8hk5pt5evssm7a0a"
        ));
        assert!(!valid_nostr_pubkey("0123456789abcdef"));
        assert!(!valid_nostr_pubkey(
            "npub1mlcawle2vuw97dscxundkg6phev0atsa5t0vakzrys8hk5pt5evssm7a0x"
        ));
        assert!(valid_nostr_relay("wss://relay.example.test"));
        assert!(valid_nostr_relay("wss://relay.example.test:444/path"));
        assert!(valid_nostr_relay("ws://127.0.0.1:9"));
        assert!(!valid_nostr_relay("https://relay.example.test"));
        assert!(!valid_nostr_relay("ws://relay.example.test"));
        assert!(!valid_nostr_relay("wss://user@relay.example.test"));
        assert!(!valid_nostr_relay("wss://relay.example.test?x=1"));
        assert!(!valid_nostr_relay("wss://relay.example.test:0"));
        assert_eq!(
            normalize_nostr_relay("WSS://RELAY.EXAMPLE.TEST:443/"),
            Some("wss://relay.example.test".into())
        );
        assert_eq!(
            normalize_nostr_relay("ws://LOCALHOST:80"),
            Some("ws://localhost".into())
        );
        assert!(
            normalized_nostr_relays(&[
                "wss://relay.example.test".into(),
                "wss://relay.example.test:443".into(),
            ])
            .is_none(),
            "relays differing only by a default port normalize to a duplicate"
        );
    }

    #[test]
    fn nostr_article_ids_use_the_boris_entity_shape() {
        for id in [
            "posts",
            "posts/index",
            "guides/intro",
            "Guides/Intro",
            "my.notes",
            "caf\u{00E9}",
            "guides/intro.md.bak",
            "a.md/b",
        ] {
            assert!(valid_nostr_article_id(id), "{id} must be valid");
        }
        assert!(valid_nostr_article_id(&"a".repeat(255)));
        assert!(!valid_nostr_article_id(&"a".repeat(256)));
        for id in [
            "",
            "/abs",
            "a\\b",
            "a//b",
            "a/../b",
            "a/./b",
            "a/b/",
            "has space",
            "has#fragment",
            "has?query",
            "has%escape",
            "guides/intro.md",
            "guides/intro.mdx",
            "intro.md",
            "recipes/carbonara.cook",
            "guides/intro.textile",
            "with_nbsp_\u{00A0}x",
            "with_emspace_\u{2003}x",
            "with_hairspace_\u{200A}x",
            "with_ideographic_\u{3000}x",
            "has\u{202F}nnbsp",
            "has\u{0B}vt",
            "has\u{0C}ff",
            "has\u{85}nel",
            "has\u{2028}ls",
            "has\u{2029}ps",
            " posts",
            "..",
        ] {
            assert!(!valid_nostr_article_id(id), "{id:?} must be invalid");
        }
    }

    struct AvailableSecrets;

    impl SecretBackend for AvailableSecrets {
        fn get(&self, name: &str) -> cv_publish::Result<Secret> {
            Err(PublishError::Secret(format!(
                "test backend has no '{name}'"
            )))
        }
    }

    fn nostr_fields(articles: &str, relays: &str, extra: &str) -> String {
        format!(
            r#""enabled":true,"pubkey":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","articles":[{articles}],"relays":[{relays}]{extra}"#
        )
    }

    fn nostr_prerequisite(root: &std::path::Path, fields: &str) -> Option<String> {
        std::fs::write(
            root.join("boris.json"),
            format!(
                "{{\"format\":\"boris-publication-profile\",\"schema_version\":1,\"publication\":{{\"target\":\"github-pages\",\"base_url\":\"https://example.test/docs\",\"origin\":\"https://example.test\",\"base_path\":\"/docs\"}},\"nostr\":{{{fields}}}}}"
            ),
        )
        .unwrap();
        let w = crate::publish::scene::writer(root);
        super::delivery_prerequisite(root, &*w.engine, &AvailableSecrets, Target::NostrNip23)
    }

    #[test]
    fn nostr_enablement_accepts_the_pinned_boris_profile_shape() {
        let d = tempfile::tempdir().unwrap();
        let fields = nostr_fields(
            r#""articles/second","articles/first""#,
            r#""ws://127.0.0.1:9""#,
            r#","timeout_ms":1000,"retries":0"#,
        );
        assert_eq!(nostr_prerequisite(d.path(), &fields), None);
    }

    #[test]
    fn nostr_profile_and_auth_keys_are_closed() {
        let d = tempfile::tempdir().unwrap();
        let mut fields = nostr_fields(
            r#""posts""#,
            r#""wss://relay.example.test""#,
            r#","nsec":"not-a-secret-but-forbidden""#,
        );
        let missing = nostr_prerequisite(d.path(), &fields).unwrap();
        assert!(missing.contains("invalid"), "{missing}");

        fields = nostr_fields(
            r#""posts""#,
            r#""wss://relay.example.test""#,
            r#","auth":{"mode":"nip42","relays":["wss://relay.example.test"],"unexpected":true}"#,
        );
        let missing = nostr_prerequisite(d.path(), &fields).unwrap();
        assert!(missing.contains("invalid"), "{missing}");
    }

    #[test]
    fn nostr_enablement_enforces_normalized_relays_count_and_budgets() {
        let d = tempfile::tempdir().unwrap();
        let duplicate = nostr_fields(
            r#""posts""#,
            r#""wss://relay.example.test","wss://relay.example.test:443""#,
            "",
        );
        let missing = nostr_prerequisite(d.path(), &duplicate).unwrap();
        assert!(missing.contains("relay endpoints"), "{missing}");

        let too_many = (0..33)
            .map(|i| format!("\"wss://relay{i}.example.test\""))
            .collect::<Vec<_>>()
            .join(",");
        let missing =
            nostr_prerequisite(d.path(), &nostr_fields(r#""posts""#, &too_many, "")).unwrap();
        assert!(missing.contains("relay endpoints"), "{missing}");

        let exactly_max = (0..32)
            .map(|i| format!("\"wss://relay{i}.example.test\""))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(
            nostr_prerequisite(d.path(), &nostr_fields(r#""posts""#, &exactly_max, "")),
            None,
            "32 distinct normalized relays are the valid Boris maximum"
        );

        for extra in [
            r#","timeout_ms":99"#,
            r#","timeout_ms":60001"#,
            r#","retries":6"#,
        ] {
            let fields = nostr_fields(r#""posts""#, r#""wss://relay.example.test""#, extra);
            let missing = nostr_prerequisite(d.path(), &fields).unwrap();
            assert!(missing.contains("relay budget"), "{missing}");
        }
    }

    #[test]
    fn present_but_null_nostr_fields_do_not_enable_the_target() {
        let d = tempfile::tempdir().unwrap();
        for extra in [
            r#","timeout_ms":null"#,
            r#","retries":null"#,
            r#","auth":null"#,
        ] {
            let fields = nostr_fields(r#""posts""#, r#""wss://relay.example.test""#, extra);
            let missing = nostr_prerequisite(d.path(), &fields).unwrap();
            assert!(missing.contains("invalid"), "{extra}: {missing}");
        }
    }

    #[test]
    fn nostr_enablement_requires_auth_relays_declared_in_the_publish_relay_set() {
        let d = tempfile::tempdir().unwrap();
        let fields = nostr_fields(
            r#""posts""#,
            r#""wss://relay.example.test""#,
            r#","auth":{"mode":"nip42","relays":["wss://other.example.test"]}"#,
        );
        let missing = nostr_prerequisite(d.path(), &fields).unwrap();
        assert!(missing.contains("auth relays"), "{missing}");

        let fields = nostr_fields(
            r#""posts""#,
            r#""wss://relay.example.test""#,
            r#","auth":{"mode":"nip42","relays":["wss://relay.example.test:443"]}"#,
        );
        let missing = nostr_prerequisite(d.path(), &fields).unwrap();
        assert!(
            missing.contains("not supported"),
            "even a normalized valid auth declaration is outside this artifact chain: {missing}"
        );
    }

    #[test]
    fn enabled_nostr_requires_a_publication_location() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("boris.json"),
            br#"{"format":"boris-publication-profile","schema_version":1,"nostr":{"enabled":true,"pubkey":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","articles":["posts"],"relays":["wss://relay.example.test"]}}"#,
        )
        .unwrap();
        let w = crate::publish::scene::writer(d.path());
        let missing = super::delivery_prerequisite(
            d.path(),
            &*w.engine,
            &AvailableSecrets,
            Target::NostrNip23,
        )
        .unwrap();
        assert!(missing.contains("publication location"), "{missing}");
    }

    #[test]
    fn nostr_enablement_requires_profile_contract_fields_and_a_real_secret_backend() {
        let d = tempfile::tempdir().unwrap();
        let profile = d.path().join("boris.json");
        std::fs::write(
            &profile,
            br#"{"format":"boris-publication-profile","schema_version":1,"publication":{"target":"github-pages","base_url":"https://example.test/docs","origin":"https://example.test","base_path":"/docs"},"nostr":{"enabled":true}}"#,
        )
        .unwrap();
        let w = crate::publish::scene::writer(d.path());
        let missing =
            super::delivery_prerequisite(d.path(), &*w.engine, &*w.secrets, Target::NostrNip23)
                .expect("enabled-only profile must not enable Nostr");
        assert!(missing.contains("author pubkey"), "{missing}");

        std::fs::write(
            &profile,
            br#"{"format":"boris-publication-profile","schema_version":1,"publication":{"target":"github-pages","base_url":"https://example.test/docs","origin":"https://example.test","base_path":"/docs"},"nostr":{"enabled":true,"pubkey":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","articles":["posts"],"relays":["wss://relay.example.test"]}}"#,
        )
        .unwrap();
        let missing =
            super::delivery_prerequisite(d.path(), &*w.engine, &*w.secrets, Target::NostrNip23)
                .expect("NoSecrets must not enable a secret-backed target");
        assert!(missing.contains("OS keychain secret backend"), "{missing}");
    }
}
