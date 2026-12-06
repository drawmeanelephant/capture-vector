//! Delivery adapters — the extension point. An adapter receives only
//! already-verified sealed bytes and reports what it *knows*: if the
//! transport may have been touched and the outcome is unclear, it must
//! say `contacted: true` so the run lands in `Unknown`, never a guess.
//! IndexNow-class pings are an [`HttpPost`] with a different body.

use crate::Observation;
use crate::plan::{PlanFile, SealedPlan, host_relative, sha256};
use crate::secrets::{Secret, SecretBackend};
use crate::targets::TargetConfig;
use cv_core::engine::{Engine, ExitClass, Verb};
use cv_core::id::StableId;
use cv_core::publish::RunStatus;
use cv_store::paths::{confined, confined_file, portable_relative};
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct Delivery<'a> {
    pub run: &'a StableId,
    pub plan: &'a SealedPlan,
    pub files: &'a [(PlanFile, Vec<u8>)],
    /// The sealed site directory the files were verified from.
    pub site: &'a Path,
    pub config: &'a TargetConfig,
    pub secrets: &'a dyn SecretBackend,
    pub engine: &'a dyn Engine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivered {
    /// Accepted for asynchronous processing; confirm via reconcile.
    Submitted,
    Complete(RunStatus),
}

/// `message` must never contain secret material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportFailure {
    pub contacted: bool,
    pub message: String,
}

impl TransportFailure {
    pub fn before_contact(m: impl Into<String>) -> Self {
        Self {
            contacted: false,
            message: m.into(),
        }
    }
    pub fn after_contact(m: impl Into<String>) -> Self {
        Self {
            contacted: true,
            message: m.into(),
        }
    }
}

pub trait DeliveryAdapter {
    fn id(&self) -> &str;
    fn deliver(&self, d: &Delivery<'_>) -> Result<Delivered, TransportFailure>;
    /// Whether [`Self::read_back`] can observe the destination.
    fn can_read_back(&self) -> bool {
        false
    }
    /// Read a delivered file back from the destination (ship-the-outputs
    /// confirmation). `None` = absent at the destination.
    fn read_back(&self, _cfg: &TargetConfig, _path: &str) -> Option<Vec<u8>> {
        None
    }
    /// Read-only observation used by reconciliation. Must never deliver.
    fn probe(&self, _plan: &SealedPlan, _cfg: &TargetConfig) -> Option<Observation> {
        None
    }
}

/// Copy the sealed bytes into a folder (staged `*.tmp` + rename).
///
/// Delivery is an overlay, not managed synchronization: paths in the sealed
/// plan are replaced with their sealed bytes, while unmanaged files — including
/// stale output from an earlier plan — are preserved and never deleted.
pub struct CopyToFolder {
    root: PathBuf,
}

impl CopyToFolder {
    /// `root` resolves relative destinations (the project root).
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }
    fn dest(&self, cfg: &TargetConfig) -> std::io::Result<PathBuf> {
        confined(&self.root, copy_destination(&cfg.destination)?)
    }
}

/// A `CopyToFolder` destination: project-relative and outside the `.cv/`
/// sidecar, whose ledger and run evidence delivered bytes must never
/// overwrite. The sidecar name is matched case-insensitively because
/// macOS and Windows volumes usually are.
pub(crate) fn copy_destination(destination: &str) -> std::io::Result<&Path> {
    let path = portable_relative(destination)?;
    // Version-control and sidecar directories are refused component-wise,
    // case-insensitively: a copy destination inside `.git` (or `.cv`, `.svn`,
    // `.hg`) lets delivered bytes overwrite repository metadata or run
    // evidence. First-component-only checks miss nested spellings like
    // `out/.git/hooks`, and macOS/Windows volumes are usually
    // case-insensitive.
    for component in destination.split('/') {
        if [".cv", ".git", ".svn", ".hg"]
            .iter()
            .any(|reserved| component.eq_ignore_ascii_case(reserved))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "copy destination contains version-control/sidecar component {component:?}"
                ),
            ));
        }
    }
    Ok(path)
}

pub const COPY_TO_FOLDER: &str = "copy-to-folder";
pub const RUN_COMMAND: &str = "run-command";
pub const HTTP_POST: &str = "http-post";

#[cfg(unix)]
fn fsync_chain(root: &Path, parents: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut chain = std::collections::BTreeSet::new();
    for dir in parents {
        let mut cur = Some(dir.as_path());
        while let Some(d) = cur {
            if !d.starts_with(root) {
                break;
            }
            chain.insert(d.to_path_buf());
            if d == root {
                break;
            }
            cur = d.parent();
        }
    }
    let mut chain: Vec<_> = chain.into_iter().collect();
    chain.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    chain
}

impl DeliveryAdapter for CopyToFolder {
    fn id(&self) -> &str {
        COPY_TO_FOLDER
    }

    fn deliver(&self, d: &Delivery<'_>) -> Result<Delivered, TransportFailure> {
        let before_contact = |e: std::io::Error| TransportFailure::before_contact(e.to_string());
        let dest = self.dest(d.config).map_err(before_contact)?;
        let paths = d
            .files
            .iter()
            .map(|(f, _)| {
                let relative = copy_destination(&d.config.destination)?.join(
                    host_relative(&f.path).map_err(|e| std::io::Error::other(e.to_string()))?,
                );
                confined_file(&self.root, &relative)
            })
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(before_contact)?;
        std::fs::create_dir_all(&dest)
            .map_err(|e| TransportFailure::before_contact(format!("create {dest:?}: {e}")))?;
        #[cfg(unix)]
        let mut parents = std::collections::BTreeSet::new();
        for ((f, bytes), p) in d.files.iter().zip(paths) {
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| TransportFailure::after_contact(format!("{}: {e}", f.path)))?;
                #[cfg(unix)]
                parents.insert(parent.to_path_buf());
            }
            let write = || -> std::io::Result<()> {
                // Fixed-length staging name (fits wherever the final name
                // does), unique per run+path; `create_new` never clobbers
                // a pre-existing sibling.
                let tag = sha256(format!("{}\0{}", d.run.0, f.path).as_bytes());
                let tag: String = tag.0[..8].iter().map(|b| format!("{b:02x}")).collect();
                let tmp = p.with_file_name(format!(".cv-tmp-{tag}"));
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&tmp)?;
                out.write_all(bytes)?;
                out.sync_all()?;
                drop(out);
                std::fs::rename(&tmp, &p)
            };
            write().map_err(|e| TransportFailure::after_contact(format!("{}: {e}", f.path)))?;
        }
        // A rename isn't durable until the containing directory is
        // fsynced; the journal records `Complete` on this return, so
        // make the tree match first. `dest`'s own create_dir_all needs
        // its parent fsynced for the same reason.
        #[cfg(unix)]
        {
            if let Some(dp) = dest.parent() {
                parents.insert(dp.to_path_buf());
            }
            // A rename is durable only after its containing directory is
            // fsynced, and a newly created directory is durable only after
            // every ancestor link is durable. Flush the complete used chain
            // deepest-first up to the project root. Windows has no directory
            // fsync equivalent on this path; there the terminal journal record
            // can acknowledge renames before the directory entries themselves
            // are guaranteed durable.
            for dir in fsync_chain(&self.root, parents) {
                std::fs::File::open(&dir)
                    .and_then(|d| d.sync_all())
                    .map_err(|e| TransportFailure::after_contact(format!("fsync {dir:?}: {e}")))?;
            }
        }
        Ok(Delivered::Complete(RunStatus::Complete))
    }

    fn can_read_back(&self) -> bool {
        true
    }

    fn read_back(&self, cfg: &TargetConfig, path: &str) -> Option<Vec<u8>> {
        let relative = copy_destination(&cfg.destination)
            .ok()?
            .join(host_relative(path).ok()?);
        std::fs::read(confined_file(&self.root, &relative).ok()?).ok()
    }

    fn probe(&self, plan: &SealedPlan, cfg: &TargetConfig) -> Option<Observation> {
        self.dest(cfg).ok()?;
        plan.validate_file_paths().ok()?;
        let ok = plan
            .files
            .iter()
            .filter(|f| {
                self.read_back(cfg, &f.path)
                    .is_some_and(|b| sha256(&b) == f.sha256)
            })
            .count();
        Some(match ok {
            0 => Observation::NotDelivered,
            n if n == plan.files.len() => Observation::Delivered(RunStatus::Complete),
            _ => Observation::Delivered(RunStatus::Partial),
        })
    }
}

/// Hand delivery to an engine verb pointed at the sealed site dir
/// (default `publish --target T --profile P --html-dir SITE`). Process
/// execution stays inside cv-engine behind the port. After the verb
/// returns, the site is re-verified against the seal: if its bytes
/// changed mid-delivery, what shipped is unknowable.
pub struct RunCommand {
    verb: fn(&TargetConfig, &Path) -> Verb,
}

impl Default for RunCommand {
    fn default() -> Self {
        Self {
            verb: |cfg, site| {
                let mut args = vec!["--target".into(), cfg.target.id().into()];
                if let Some(profile) = &cfg.profile {
                    args.extend(["--profile".into(), profile.clone()]);
                }
                args.extend(["--html-dir".into(), site.to_string_lossy().into_owned()]);
                Verb::Custom {
                    name: "publish".into(),
                    args,
                }
            },
        }
    }
}

impl RunCommand {
    pub fn new(verb: fn(&TargetConfig, &Path) -> Verb) -> Self {
        Self { verb }
    }
}

impl DeliveryAdapter for RunCommand {
    fn id(&self) -> &str {
        RUN_COMMAND
    }

    fn deliver(&self, d: &Delivery<'_>) -> Result<Delivered, TransportFailure> {
        let verb = (self.verb)(d.config, d.site);
        let out = match d.engine.run(&verb, Box::new(|_| {})) {
            Ok(ExitClass::Ok) => Ok(Delivered::Complete(RunStatus::Complete)),
            // Rejected at argument parsing: nothing was sent.
            Ok(ExitClass::UsageError) => {
                return Err(TransportFailure::before_contact("usage error"));
            }
            Ok(other) => Err(TransportFailure::after_contact(format!("exit {other:?}"))),
            Err(e) => Err(TransportFailure::after_contact(format!("engine: {e}"))),
        };
        if crate::plan::load_sealed(d.site, d.plan).is_err() {
            return Err(TransportFailure::after_contact(
                "sealed site changed during delivery",
            ));
        }
        out
    }
}

/// HTTP transport port — the shell supplies the real client.
///
/// Auth is a *header* the transport writes — `("Authorization",
/// &secret)` — never material to fold into the URL or request line.
/// Keeping the shape header-only means a transport that logs the
/// request line can't leak a credential by accident. When the real
/// transport lands it must be: https-only, explicit timeout, bounded
/// response body, no cross-origin redirect while an auth header is
/// attached, and it must never log URL+auth together.
pub trait HttpTransport {
    fn post(
        &self,
        url: &str,
        auth_header: Option<(&'static str, &Secret)>,
        content_type: &str,
        body: &[u8],
    ) -> Result<u16, TransportFailure>;
}

/// POST a JSON manifest of the shipped pages (IndexNow-shaped
/// `{"host","urlList"}`) to `config.destination`.
pub struct HttpPost<T> {
    pub transport: T,
    /// Keychain name of a bearer token, if the endpoint needs one.
    pub secret: Option<String>,
}

impl<T: HttpTransport> DeliveryAdapter for HttpPost<T> {
    fn id(&self) -> &str {
        HTTP_POST
    }

    fn deliver(&self, d: &Delivery<'_>) -> Result<Delivered, TransportFailure> {
        let auth_header = match &self.secret {
            Some(name) => Some((
                "Authorization",
                d.secrets
                    .get(name)
                    .map_err(|e| TransportFailure::before_contact(e.to_string()))?,
            )),
            None => None,
        };
        let base = d.config.deploy.base_url.trim_end_matches('/');
        let host = base
            .split("://")
            .nth(1)
            .unwrap_or(base)
            .split('/')
            .next()
            .unwrap_or("");
        let urls: Vec<String> = d
            .plan
            .files
            .iter()
            .filter(|f| {
                crate::publisher::is_html_page(f.kind.as_deref()) && f.advertised != Some(false)
            })
            .map(|f| format!("{base}/{}", f.path))
            .collect();
        let body = serde_json::to_vec(&serde_json::json!({ "host": host, "urlList": urls }))
            .map_err(|e| TransportFailure::before_contact(e.to_string()))?;
        let status = self.transport.post(
            &d.config.destination,
            auth_header.as_ref().map(|(n, s)| (*n, s)),
            "application/json",
            &body,
        )?;
        match status {
            200 | 201 | 204 => Ok(Delivered::Complete(RunStatus::Complete)),
            202 => Ok(Delivered::Submitted),
            400..=499 => Ok(Delivered::Complete(RunStatus::Failed)),
            s => Err(TransportFailure::after_contact(format!("http {s}"))),
        }
    }
}

/// `Delivery.adapter` id for the native Boris Nostr NIP-23 chain. This is
/// intentionally distinct from copy-to-folder: the destination is a relay set,
/// and payload bytes are Boris's signed events rather than the HTML tree.
pub const NOSTR_NIP23: &str = "nostr-nip23-artifact-chain";

const NOSTR_SECRET: &str = "nostr-nsec";

/// The native `nostr plan → nostr sign --key-stdin → nostr publish` chain.
/// It never constructs the invalid generic `publish --target` spelling. The
/// unsigned plan must still hash to the preflight seal before a secret is
/// read; the signed bundle and publish report must bind back to those exact
/// artifact bytes before any relay classification is believed.
pub struct NostrArtifactChain;

fn run_relative(plan: &SealedPlan, file: &str) -> Result<String, TransportFailure> {
    let run_dir = plan
        .site
        .strip_suffix("/site")
        .ok_or_else(|| TransportFailure::before_contact("sealed Nostr site path is malformed"))?;
    Ok(format!("{run_dir}/{file}"))
}

fn artifact_path(d: &Delivery<'_>, file: &str) -> Result<PathBuf, TransportFailure> {
    let run_dir = d
        .site
        .parent()
        .ok_or_else(|| TransportFailure::before_contact("sealed run directory is unavailable"))?;
    if file.contains('/') || file == "." || file == ".." {
        return Err(TransportFailure::before_contact(
            "sealed Nostr artifact file name is malformed",
        ));
    }
    Ok(run_dir.join(file))
}

fn read_exact(path: &Path, expected: &str) -> Result<Vec<u8>, TransportFailure> {
    std::fs::read(path).map_err(|e| {
        TransportFailure::before_contact(format!("Nostr artifact {expected} is unreadable: {e}"))
    })
}

fn unchanged(path: &Path, bytes: &[u8]) -> bool {
    std::fs::read(path).is_ok_and(|now| now == bytes)
}

fn hex_digest(bytes: &[u8]) -> String {
    sha256(bytes).to_hex()
}

fn nostr_failure(e: impl std::fmt::Display) -> TransportFailure {
    TransportFailure::before_contact(format!("Nostr artifact chain refused before contact: {e}"))
}

/// argv after `boris` for exact-artifact Nostr publication. Kept as one
/// mechanical constructor so the checked-in CLI contract can pin the spelling;
/// Boris owns everything the command means.
pub fn nostr_publish_args(plan: &str, bundle: &str, report: &str) -> Vec<String> {
    vec![
        "publish".into(),
        "--plan".into(),
        plan.into(),
        "--bundle".into(),
        bundle.into(),
        "--out".into(),
        report.into(),
    ]
}

impl DeliveryAdapter for NostrArtifactChain {
    fn id(&self) -> &str {
        NOSTR_NIP23
    }

    fn deliver(&self, d: &Delivery<'_>) -> Result<Delivered, TransportFailure> {
        let seal = d.plan.nostr.as_ref().ok_or_else(|| {
            TransportFailure::before_contact("sealed plan carries no Nostr artifact chain")
        })?;
        let plan_file = artifact_path(d, &seal.plan_file)?;
        let bundle_file = artifact_path(d, &seal.bundle_file)?;
        let report_file = artifact_path(d, &seal.report_file)?;
        let plan_rel = run_relative(d.plan, &seal.plan_file)?;
        let bundle_rel = run_relative(d.plan, &seal.bundle_file)?;
        let report_rel = run_relative(d.plan, &seal.report_file)?;

        let unsigned = read_exact(&plan_file, &seal.plan_file)?;
        if sha256(&unsigned) != seal.plan_sha256 {
            return Err(TransportFailure::before_contact(
                "sealed unsigned Nostr plan no longer matches preflight",
            ));
        }
        let plan_contract =
            cv_contracts::nostr::decode_publication_plan(&unsigned).map_err(nostr_failure)?;
        if plan_contract.author.expected_pubkey != seal.expected_pubkey {
            return Err(TransportFailure::before_contact(
                "unsigned Nostr plan author differs from the preflight seal",
            ));
        }

        let secret = d.secrets.get(NOSTR_SECRET).map_err(|e| {
            TransportFailure::before_contact(format!(
                "keychain item {NOSTR_SECRET} is unavailable: {e}"
            ))
        })?;
        if bundle_file.exists() {
            std::fs::remove_file(&bundle_file).map_err(|e| {
                TransportFailure::before_contact(format!("stale signed Nostr bundle: {e}"))
            })?;
        }
        let key = secret.expose().as_bytes().to_vec();
        drop(secret);
        let signed = d
            .engine
            .sign_nostr(
                &plan_rel,
                &bundle_rel,
                &key,
                &cv_core::engine::CancelToken::new(),
            )
            .map_err(|e| nostr_failure(format!("sign could not run: {e}")))?;
        // `key` is an ordinary temporary buffer because the core engine port
        // borrows bytes; wipe it immediately after the engine call returns.
        let mut key = key;
        use zeroize::Zeroize;
        key.zeroize();
        if signed.exit != ExitClass::Ok {
            return Err(TransportFailure::before_contact(format!(
                "nostr sign failed before relay contact: {:?}",
                signed.exit
            )));
        }

        let bundle = read_exact(&bundle_file, &seal.bundle_file)?;
        let bundle_contract =
            cv_contracts::nostr::decode_signed_bundle(&bundle).map_err(nostr_failure)?;
        let plan_digest = hex_digest(&unsigned);
        if bundle_contract.plan.digest != plan_digest
            || bundle_contract.plan.format != cv_contracts::nostr::PLAN_FORMAT
            || bundle_contract.plan.schema_version != cv_contracts::nostr::SCHEMA_VERSION
        {
            return Err(TransportFailure::before_contact(
                "signed Nostr bundle does not bind the sealed unsigned plan digest",
            ));
        }
        if bundle_contract.signer.pubkey != plan_contract.author.expected_pubkey {
            return Err(TransportFailure::before_contact(
                "signed Nostr bundle signer differs from the plan's expected author",
            ));
        }
        let mut planned: Vec<_> = plan_contract
            .articles
            .iter()
            .map(|a| (a.entity_id.as_str(), a.intention_digest.as_str()))
            .collect();
        planned.sort_unstable();
        let mut signed_articles: Vec<_> = bundle_contract
            .articles
            .iter()
            .filter(|a| a.disposition == "signed")
            .map(|a| (a.entity_id.as_str(), a.intention_digest.as_str()))
            .collect();
        signed_articles.sort_unstable();
        if planned != signed_articles
            || bundle_contract
                .articles
                .iter()
                .any(|a| a.disposition == "signed" && !a.signature_verified)
        {
            return Err(TransportFailure::before_contact(
                "signed Nostr bundle does not cover exactly the planned articles",
            ));
        }
        let bundle_digest = hex_digest(&bundle);
        let before_plan = unsigned.clone();
        let before_bundle = bundle.clone();
        if report_file.exists() {
            std::fs::remove_file(&report_file).map_err(|e| {
                TransportFailure::before_contact(format!("stale Nostr publish report: {e}"))
            })?;
        }

        let publish = Verb::Custom {
            name: "nostr".into(),
            args: nostr_publish_args(&plan_rel, &bundle_rel, &report_rel),
        };
        match d.engine.run(&publish, Box::new(|_| {})) {
            Ok(ExitClass::Ok) => {}
            Ok(ExitClass::ContentFailure | ExitClass::UsageError) => {
                return Err(TransportFailure::before_contact(
                    "nostr publish refused the exact sealed artifact invocation before contact",
                ));
            }
            Ok(exit) => {
                return Err(TransportFailure::after_contact(format!(
                    "nostr publish exited {exit:?}; relay contact is uncertain"
                )));
            }
            Err(e) => {
                return Err(TransportFailure::after_contact(format!(
                    "nostr publish process failed after possible relay contact: {e}"
                )));
            }
        }
        if !unchanged(&plan_file, &before_plan) || !unchanged(&bundle_file, &before_bundle) {
            return Err(TransportFailure::after_contact(
                "sealed Nostr input artifacts changed during publish",
            ));
        }
        let report_bytes = std::fs::read(&report_file).map_err(|e| {
            TransportFailure::after_contact(format!(
                "nostr publish produced no durable relay report: {e}"
            ))
        })?;
        let report = cv_contracts::nostr::decode_publish_report(&report_bytes).map_err(|e| {
            TransportFailure::after_contact(format!("nostr relay report is invalid: {e}"))
        })?;
        if report.plan.digest != plan_digest
            || report.bundle.digest != bundle_digest
            || report.plan.format != cv_contracts::nostr::PLAN_FORMAT
            || report.plan.schema_version != cv_contracts::nostr::SCHEMA_VERSION
            || report.bundle.format != cv_contracts::nostr::BUNDLE_FORMAT
            || report.bundle.schema_version != cv_contracts::nostr::SCHEMA_VERSION
            || report.signer.pubkey != plan_contract.author.expected_pubkey
        {
            return Err(TransportFailure::after_contact(
                "nostr relay report does not bind the exact signed input artifacts",
            ));
        }
        use cv_contracts::nostr::Classification as C;
        let status = match report.classification {
            C::Complete => RunStatus::Complete,
            C::Partial => RunStatus::Partial,
            C::Failed => RunStatus::Failed,
            C::Incomplete => RunStatus::Incomplete,
        };
        Ok(Delivered::Complete(status))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::fsync_chain;
    use std::path::{Path, PathBuf};

    #[test]
    fn copy_fsync_chain_is_complete_and_deepest_first() {
        let root = Path::new("/project");
        let chain = fsync_chain(
            root,
            [
                PathBuf::from("/project/deploy/guides"),
                PathBuf::from("/project"),
                PathBuf::from("/elsewhere/deploy"),
            ],
        );
        let pos = |p: &Path| chain.iter().position(|x| x == p).unwrap_or(usize::MAX);
        assert_eq!(chain.first().unwrap(), Path::new("/project/deploy/guides"));
        assert_eq!(chain.last().unwrap(), root);
        assert!(
            pos(Path::new("/project/deploy/guides")) < pos(Path::new("/project/deploy"))
                && pos(Path::new("/project/deploy")) < pos(root),
            "deepest-first chain: {chain:?}"
        );
        assert!(!chain.iter().any(|p| p.starts_with("/elsewhere")));
    }
}
