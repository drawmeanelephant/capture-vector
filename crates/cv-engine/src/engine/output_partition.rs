//! Workspace write-authority validation before Boris is spawned.
//!
//! Capture Vector owns only the questions in this file: is a write confined
//! to the workspace, does it cross `.cv`/workspace metadata, and does it
//! overlap the configured content input? Boris-owned target selection,
//! layout/theme input protection, target-overlap rules, and artifact legality
//! are deliberately absent. The small set of write-candidate spellings and
//! sibling implementation paths comes from the pinned, generated authority
//! oracle in `fixtures/boris-authority-oracle.json`.

use super::EngineConfig;
use crate::error::{EngineError, Result};
use crate::paths::{
    canonical_parts as path_canonical_parts, normalize_component, normalized_parts,
};
use crate::verbs::{flag_value, validate_standard_site_boundary};
use cv_contracts::authority::{AuthorityOracle, decode_authority_oracle};
use cv_contracts::profile::{PublicationProfile, decode_publication_profile};
use cv_core::engine::BORIS_PIN;
use cv_core::engine::Verb;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const ORACLE_JSON: &str = include_str!("../../../../fixtures/boris-authority-oracle.json");

fn authority_oracle() -> Result<&'static AuthorityOracle> {
    static ORACLE: OnceLock<std::result::Result<AuthorityOracle, String>> = OnceLock::new();
    let decoded = ORACLE
        .get_or_init(|| decode_authority_oracle(ORACLE_JSON.as_bytes()).map_err(|e| e.to_string()));
    let oracle = decoded.as_ref().map_err(|e| {
        EngineError::Refused(format!("Boris authority oracle cannot be decoded: {e}"))
    })?;
    if oracle.engine.version != BORIS_PIN.version
        || oracle.engine.vcs_revision != BORIS_PIN.vcs_revision
    {
        return Err(EngineError::Refused(format!(
            "Boris authority oracle is for {} ({}), but Capture Vector is pinned to {} ({}); refresh scripts/capture-authority-oracle.py",
            oracle.engine.version,
            oracle.engine.vcs_revision,
            BORIS_PIN.version,
            BORIS_PIN.vcs_revision
        )));
    }
    Ok(oracle)
}

pub(crate) fn transient_suffixes(kind: &str) -> Result<&'static [String]> {
    authority_oracle()?
        .output_kinds
        .iter()
        .find(|entry| entry.kind == kind)
        .map(|entry| entry.transient_suffixes.as_slice())
        .ok_or_else(|| {
            EngineError::Refused(format!(
                "Boris authority oracle has no output-kind entry for {kind:?}"
            ))
        })
}

fn oracle_input_flag() -> Result<&'static str> {
    Ok(authority_oracle()?.cli.input_flag.as_str())
}

fn oracle_profile_flag() -> Result<&'static str> {
    Ok(authority_oracle()?.cli.profile_flag.as_str())
}

fn relative_parts(raw: &str, what: &str) -> Result<Vec<String>> {
    let path = Path::new(raw);
    if path.is_absolute() || raw.trim().is_empty() || raw.contains('\\') {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} must be a workspace-relative path"
        )));
    }
    let parts = path
        .components()
        .filter(|c| *c != std::path::Component::CurDir)
        .map(|c| match c {
            std::path::Component::Normal(n) => Ok(n.to_string_lossy().into_owned()),
            std::path::Component::ParentDir => Ok("..".to_string()),
            _ => Err(EngineError::Refused(format!(
                "{what} {raw:?} must be a workspace-relative path"
            ))),
        })
        .collect::<Result<Vec<_>>>()?;
    if parts.is_empty() {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} must name a workspace-relative child, not the workspace root"
        )));
    }
    Ok(parts)
}

fn overlaps(a: &[String], b: &[String]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn owned_cv_output(parts: &[String]) -> bool {
    let lanes = [
        [".cv", "publish"],
        [".cv", "ir"],
        [".cv", "ir.staging"],
        [".cv", "out"],
    ]
    .iter()
    .map(|lane| lane.map(str::to_string).to_vec())
    .collect::<Vec<Vec<String>>>();
    if lanes.iter().any(|lane| parts.starts_with(lane)) {
        return true;
    }
    // IR staging transients are Capture Vector lanes, but their sibling
    // spellings are pinned-Boris write evidence rather than literals here.
    let Ok(suffixes) = transient_suffixes("ir") else {
        return false;
    };
    [".cv/ir", ".cv/ir.staging"].iter().any(|lane| {
        suffixes.iter().any(|suffix| {
            let transient = normalized_parts(Path::new(&format!("{lane}{suffix}")));
            parts.starts_with(&transient)
        })
    })
}

fn output_cfg(cfg: &EngineConfig, input: Option<&str>) -> Result<EngineConfig> {
    let mut cfg = cfg.clone();
    if let Some(input) = input {
        let absolute = Path::new(input).is_absolute();
        if input.trim().is_empty()
            || input != input.trim()
            || (!absolute && input != "." && cv_store::paths::portable_relative(input).is_err())
        {
            return Err(EngineError::Refused(format!(
                "content input {input:?} is not a usable workspace content authority"
            )));
        }
        cfg.content_input = input.into();
    }
    Ok(cfg)
}

fn path_from_parts(root: &Path, parts: &[String]) -> PathBuf {
    parts
        .iter()
        .fold(root.to_path_buf(), |p, part| p.join(part))
}

fn partition_parts(path: &Path, what: &str) -> Result<Vec<String>> {
    path_canonical_parts(path).map_err(|e| {
        EngineError::Refused(format!(
            "{what} cannot be canonicalized for partition validation: {e}"
        ))
    })
}

fn collapse_parts_from(
    mut out: Vec<String>,
    raw: &str,
    raw_parts: &[String],
    what: &str,
) -> Result<Vec<String>> {
    for part in raw_parts {
        if part == ".." {
            if out.pop().is_none() {
                return Err(EngineError::Refused(format!(
                    "{what} {raw:?} escapes the workspace through parent traversal"
                )));
            }
        } else {
            out.push(normalize_component(part));
        }
    }
    if out.is_empty() {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} must name a workspace-relative child, not the workspace root"
        )));
    }
    Ok(out)
}

fn collapse_relative_parts(raw: &str, raw_parts: &[String], what: &str) -> Result<Vec<String>> {
    collapse_parts_from(Vec::new(), raw, raw_parts, what)
}

fn validate_output_location(
    cfg: &EngineConfig,
    output_path: &Path,
    lexical: &[String],
    raw: &str,
    what: &str,
) -> Result<()> {
    let absolute = partition_parts(output_path, what)?;
    let root_parts = partition_parts(&cfg.root, what)?;
    let Some(relative) = absolute.strip_prefix(root_parts.as_slice()) else {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} resolves outside the workspace"
        )));
    };

    let cv = [".cv".to_string()];
    let boris_meta = [".boris".to_string()];
    let profile = ["boris.json".to_string()];
    if overlaps(lexical, &profile) || overlaps(relative, &profile) {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} overlaps workspace profile metadata"
        )));
    }
    let cv_violation = |parts: &[String]| parts.starts_with(&cv) && !owned_cv_output(parts);
    if cv_violation(lexical) || cv_violation(relative) {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} overlaps Capture Vector metadata outside an owned output lane"
        )));
    }
    if (lexical.starts_with(&boris_meta) || relative.starts_with(&boris_meta)) && raw != ".boris" {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} overlaps Boris metadata"
        )));
    }

    let configured = &cfg.content_input;
    let input_path = if configured.is_absolute() {
        configured.clone()
    } else {
        cfg.root.join(configured)
    };
    let input_parts = partition_parts(&input_path, what)?;
    let input = configured.to_string_lossy();
    if input_parts == root_parts {
        let html = normalize_component(&cfg.html_dir);
        let html_transient = transient_suffixes("html")?.iter().any(|suffix| {
            let parts = normalized_parts(Path::new(&format!("{}{suffix}", cfg.html_dir)));
            lexical.starts_with(&parts) || relative.starts_with(&parts)
        });
        let derived = relative.starts_with(&cv)
            || relative.starts_with(&boris_meta)
            || relative.first().is_some_and(|p| *p == html)
            || html_transient;
        if !derived {
            return Err(EngineError::Refused(format!(
                "{what} {raw:?} overlaps the workspace content input, which is the workspace root"
            )));
        }
    } else if overlaps(&absolute, &input_parts) {
        return Err(EngineError::Refused(format!(
            "{what} {raw:?} overlaps the workspace content input {input:?}"
        )));
    }
    Ok(())
}

pub(super) fn validate_output_path(cfg: &EngineConfig, raw: &str, what: &str) -> Result<()> {
    let raw_parts = relative_parts(raw, what)?;
    let lexical = collapse_relative_parts(raw, &raw_parts, what)?;
    let output_path = path_from_parts(&cfg.root, &raw_parts);
    validate_output_location(cfg, &output_path, &lexical, raw, what)
}

fn validate_profile_output_at_base(
    cfg: &EngineConfig,
    base: &Path,
    raw: &str,
    what: &str,
) -> Result<PathBuf> {
    let raw_parts = relative_parts(raw, what)?;
    let root_parts = partition_parts(&cfg.root, what)?;
    let base_parts = partition_parts(base, what)?;
    let base_relative = base_parts
        .strip_prefix(root_parts.as_slice())
        .map(|prefix| prefix.to_vec())
        .unwrap_or_default();
    let lexical = collapse_parts_from(base_relative, raw, &raw_parts, what)?;
    let output_path = path_from_parts(base, &raw_parts);
    validate_output_location(cfg, &output_path, &lexical, raw, what)?;
    Ok(output_path)
}

fn validate_group_physical_aliases(validated: &[(String, PathBuf)], label: &str) -> Result<()> {
    let mut canonical = Vec::new();
    for (raw, path) in validated {
        canonical.push((raw.clone(), partition_parts(path, label)?));
    }
    for (index, (left_raw, left)) in canonical.iter().enumerate() {
        for (right_raw, right) in &canonical[index + 1..] {
            if overlaps(left, right) {
                return Err(EngineError::Refused(format!(
                    "{label} {left_raw:?} and {right_raw:?} physically overlap"
                )));
            }
        }
    }
    Ok(())
}

fn validate_candidate(
    cfg: &EngineConfig,
    raw: &str,
    what: &str,
    kind: &str,
) -> Result<Vec<(String, PathBuf)>> {
    validate_output_path(cfg, raw, what)?;
    let raw_parts = relative_parts(raw, what)?;
    let output_path = path_from_parts(&cfg.root, &raw_parts);
    let mut validated = vec![(raw.to_string(), output_path)];
    for suffix in transient_suffixes(kind)? {
        let derived = format!("{raw}{suffix}");
        validate_output_path(cfg, &derived, "derived stage output")?;
        let parts = relative_parts(&derived, "derived stage output")?;
        validated.push((derived, path_from_parts(&cfg.root, &parts)));
    }
    validate_group_physical_aliases(&validated, what)?;
    Ok(validated)
}

fn validate_profile_candidate(
    cfg: &EngineConfig,
    base: &Path,
    raw: &str,
    what: &str,
    kind: Option<&str>,
) -> Result<Vec<(String, PathBuf)>> {
    let output_path = validate_profile_output_at_base(cfg, base, raw, what)?;
    let mut validated = vec![(raw.to_string(), output_path)];
    if let Some(kind) = kind {
        for suffix in transient_suffixes(kind)? {
            let derived = format!("{raw}{suffix}");
            let path = validate_profile_output_at_base(
                cfg,
                base,
                &derived,
                "profile derived stage output",
            )?;
            validated.push((derived, path));
        }
    }
    validate_group_physical_aliases(&validated, what)?;
    Ok(validated)
}

fn flag_value_at<'a>(args: &'a [String], i: usize, flag: &str) -> Option<&'a str> {
    let arg = &args[i];
    if arg == flag {
        args.get(i + 1).map(String::as_str)
    } else {
        arg.strip_prefix(flag)?.strip_prefix('=')
    }
}

fn explicit_cli_candidates(cfg: &EngineConfig, args: &[String]) -> Result<()> {
    let oracle = authority_oracle()?;
    for (i, _) in args.iter().enumerate() {
        for output in &oracle.cli.output_flags {
            if let Some(value) = flag_value_at(args, i, &output.flag) {
                if output.flag == "--out" && value.trim_start_matches("./") == ".boris" {
                    return Err(EngineError::Refused(format!(
                        "{} {value:?} overlaps Boris metadata",
                        output.flag
                    )));
                }
                validate_candidate(cfg, value, &output.flag, &output.kind)?;
            }
        }
        for output in &oracle.cli.assignment_output_flags {
            if let Some(value) = flag_value_at(args, i, &output.flag)
                && let Some((_, output_path)) = value.split_once('=')
            {
                validate_candidate(cfg, output_path, &output.flag, &output.kind)?;
            }
        }
    }
    for output in &oracle.cli.boolean_outputs {
        if args.iter().any(|arg| arg == &output.flag) {
            validate_candidate(cfg, &output.output, &output.flag, &output.kind)?;
        }
    }
    Ok(())
}

fn redirected_from_default_html(args: &[String]) -> Result<bool> {
    let oracle = authority_oracle()?;
    for (i, _) in args.iter().enumerate() {
        for output in &oracle.cli.output_flags {
            if flag_value_at(args, i, &output.flag).is_some()
                && matches!(
                    output.kind.as_str(),
                    "html" | "ir" | "rag" | "context" | "llms" | "rss"
                )
            {
                return Ok(true);
            }
        }
        for output in &oracle.cli.assignment_output_flags {
            if flag_value_at(args, i, &output.flag).is_some() {
                return Ok(true);
            }
        }
    }
    Ok(oracle
        .cli
        .boolean_outputs
        .iter()
        .any(|output| args.iter().any(|arg| arg == &output.flag)))
}

fn validate_default_html_output(cfg: &EngineConfig, name: &str, args: &[String]) -> Result<()> {
    if !matches!(name, "build" | "watch") || flag_value(args, oracle_profile_flag()?).is_some() {
        return Ok(());
    }
    if !redirected_from_default_html(args)? {
        let effective = output_cfg(cfg, flag_value(args, oracle_input_flag()?))?;
        validate_candidate(&effective, "dist", "default HTML output", "html")?;
    }
    Ok(())
}

fn validate_custom_outputs(cfg: &EngineConfig, args: &[String]) -> Result<()> {
    let effective = output_cfg(cfg, flag_value(args, oracle_input_flag()?))?;
    explicit_cli_candidates(&effective, args)
}

fn validate_custom_init_targets(cfg: &EngineConfig, args: &[String]) -> Result<()> {
    let mut i = 0;
    let mut positional_only = false;
    let mut positional_count = 0;
    while i < args.len() {
        let arg = &args[i];
        if !positional_only && arg == "--" {
            positional_only = true;
        } else if !positional_only && arg == "--type" {
            i += 1;
        } else if !positional_only && (arg.starts_with("--type=") || arg == "--quiet") {
            // No positional candidate here.
        } else if !positional_only && arg.starts_with('-') {
            // Unknown flags remain Boris's usage-error domain. A following
            // non-flag token is still conservatively validated as a possible
            // positional target.
        } else {
            positional_count += 1;
            validate_output_path(cfg, arg, "init target")?;
        }
        i += 1;
    }
    let informational = args
        .iter()
        .any(|a| matches!(a.as_str(), "-h" | "--help" | "-V" | "--version"));
    if positional_count == 0 && !informational {
        validate_output_path(cfg, ".", "implicit init target")?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileOutputScope {
    Explicit,
    Managed,
    Watch,
}

fn profile_write_candidates(
    profile: &PublicationProfile,
) -> Vec<(String, Option<&'static str>, &'static str)> {
    let mut outputs = Vec::new();
    for target in &profile.targets {
        outputs.push((target.output.clone(), Some("html"), "profile target output"));
        if let Some(sitemap) = &target.sitemap {
            outputs.push((
                format!("{}/{}", target.output, sitemap.path),
                None,
                "profile artifact output",
            ));
        }
        if let Some(llms) = &target.llms {
            outputs.push((
                format!("{}/{}", target.output, llms.path),
                Some("llms"),
                "profile artifact output",
            ));
        }
        if let Some(rss) = &target.rss {
            outputs.push((
                format!("{}/{}", target.output, rss.path),
                Some("rss"),
                "profile artifact output",
            ));
        }
    }
    if let Some(edition) = &profile.editions.ir {
        outputs.push((edition.output.clone(), Some("ir"), "profile target output"));
    }
    if let Some(edition) = &profile.editions.rag {
        outputs.push((edition.output.clone(), Some("rag"), "profile target output"));
    }
    if let Some(edition) = &profile.editions.context {
        outputs.push((
            edition.output.clone(),
            Some("context"),
            "profile target output",
        ));
    }
    outputs
}

fn profile_effective_cfg(
    cfg: &EngineConfig,
    profile: &PublicationProfile,
    base: &Path,
    args: &[String],
) -> Result<EngineConfig> {
    let invocation_input = flag_value(args, oracle_input_flag()?);
    let mut effective = output_cfg(cfg, invocation_input)?;
    if let Some(input) = invocation_input {
        if !Path::new(input).is_absolute() {
            let input_parts = relative_parts(input, "invocation input")?;
            effective.content_input = path_from_parts(base, &input_parts);
        }
    } else {
        let input = profile.input.as_deref().unwrap_or("content");
        let input_parts = relative_parts(input, "profile input")?;
        effective.content_input = path_from_parts(base, &input_parts);
    }
    Ok(effective)
}

fn managed_profile_scope_check(
    cfg: &EngineConfig,
    scope: ProfileOutputScope,
    candidates: &[(String, PathBuf)],
) -> Result<()> {
    if scope == ProfileOutputScope::Explicit {
        return Ok(());
    }
    let root = partition_parts(&cfg.root, "workspace")?;
    let seat_allowed = if scope == ProfileOutputScope::Watch {
        let mut seats = vec![cfg.html_dir.clone()];
        for suffix in transient_suffixes("html")? {
            seats.push(format!("{}{suffix}", cfg.html_dir));
        }
        seats
            .iter()
            .map(|seat| partition_parts(&cfg.root.join(seat), "watch HTML output"))
            .collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    for (raw, path) in candidates {
        let absolute = partition_parts(path, "profile output")?;
        let relative = absolute.strip_prefix(root.as_slice()).unwrap_or_default();
        if scope == ProfileOutputScope::Watch
            && !seat_allowed.iter().any(|seat| absolute.starts_with(seat))
        {
            return Err(EngineError::Refused(format!(
                "profile output {raw:?} is outside the watch's HTML output partition {:?}",
                cfg.html_dir
            )));
        }
        if relative
            .first()
            .is_some_and(|part| matches!(part.as_str(), ".cv" | ".boris"))
        {
            return Err(EngineError::Refused(format!(
                "managed profile output {raw:?} overlaps workspace metadata or a Capture Vector output lane"
            )));
        }
    }
    Ok(())
}

fn validate_profile_declared_outputs(
    cfg: &EngineConfig,
    name: &str,
    args: &[String],
    scope: ProfileOutputScope,
) -> Result<()> {
    if !matches!(name, "build" | "validate" | "watch" | "proof") {
        return Ok(());
    }
    let Some(profile_name) = flag_value(args, oracle_profile_flag()?) else {
        return Ok(());
    };
    let (profile_path, profile) = read_profile(cfg, profile_name)?;
    let base = profile_path.parent().unwrap_or(&cfg.root);
    let effective = profile_effective_cfg(cfg, &profile, base, args)?;
    let mut validated = Vec::new();
    for (raw, kind, what) in profile_write_candidates(&profile) {
        validated.extend(validate_profile_candidate(
            &effective, base, &raw, what, kind,
        )?);
    }
    managed_profile_scope_check(cfg, scope, &validated)
}

pub(super) fn read_profile(
    cfg: &EngineConfig,
    profile: &str,
) -> Result<(PathBuf, PublicationProfile)> {
    let path = cfg.root.canonicalize()?.join(profile);
    let refusal = |operation: &str, error: &dyn std::fmt::Display| {
        EngineError::Refused(format!(
            "publication profile {} cannot be {operation} for output inspection: {error}",
            path.display()
        ))
    };
    let metadata = std::fs::symlink_metadata(&path).map_err(|e| refusal("read", &e))?;
    if !metadata.is_file() || cv_store::paths::is_link(&metadata) {
        return Err(refusal("read", &"expected a regular file"));
    }
    use std::io::Read;
    const PROFILE_LIMIT: u64 = 256 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|file| file.take(PROFILE_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| refusal("read", &e))?;
    if bytes.len() as u64 > PROFILE_LIMIT {
        return Err(refusal("read", &"profile exceeds 256 KiB"));
    }
    let value = decode_publication_profile(&bytes).map_err(|e| refusal("parsed", &e))?;
    Ok((path, value))
}

fn validate_profile_watch_flags(args: &[String]) -> Result<()> {
    // A managed watch owns exactly one HTML output partition. Most blocked
    // selectors come from the captured oracle; the two public-location
    // controls are extra watch-boundary inputs because they change the same
    // publication target without naming a direct workspace output.
    const EXTRA_BOUNDARY_FLAGS: &[&str] = &["--site-url", "--pages-base-url"];
    let oracle = authority_oracle()?;
    if let Some(flag) = args
        .iter()
        .map(|arg| arg.split('=').next().unwrap_or(arg))
        .find(|flag| {
            EXTRA_BOUNDARY_FLAGS.contains(flag)
                || oracle.cli.html_markers.iter().any(|known| known == flag)
                || oracle
                    .cli
                    .output_flags
                    .iter()
                    .any(|known| known.flag == *flag)
                || oracle
                    .cli
                    .boolean_outputs
                    .iter()
                    .any(|known| known.flag == *flag)
        })
    {
        return Err(EngineError::Refused(format!(
            "{flag} cannot be combined with a publication profile in a managed watch"
        )));
    }
    Ok(())
}

pub(super) fn validate_watch_output_paths(cfg: &EngineConfig, args: &[String]) -> Result<()> {
    if flag_value(args, oracle_profile_flag()?).is_some() {
        validate_profile_watch_flags(args)?;
        return validate_profile_declared_outputs(cfg, "watch", args, ProfileOutputScope::Watch);
    }
    let effective = output_cfg(cfg, flag_value(args, oracle_input_flag()?))?;
    validate_candidate(&effective, &cfg.html_dir, "watch HTML output", "html")?;
    let verb = Verb::Custom {
        name: "watch".into(),
        args: args.to_vec(),
    };
    validate_verb_output_paths(cfg, &verb, args)
}

pub(super) fn validate_verb_output_paths(
    cfg: &EngineConfig,
    verb: &Verb,
    args: &[String],
) -> Result<()> {
    if let Verb::Ir { out, input } = verb {
        let effective = output_cfg(cfg, input.as_deref())?;
        validate_candidate(&effective, out, "IR output", "ir")?;
    }
    if let Verb::Init { dir, .. } = verb {
        validate_output_path(cfg, dir, "init target")?;
    }
    if let Verb::Export { kind } = verb {
        use cv_core::engine::ExportKind;
        let (output, kind_name) = match kind {
            ExportKind::Out => (".boris", "ir"),
            ExportKind::Rag => ("rag", "rag"),
            ExportKind::Context => ("context", "context"),
            ExportKind::Llms => ("llms.txt", "llms"),
            ExportKind::Rss => ("rss.xml", "rss"),
            ExportKind::Sitemap => ("dist", "html"),
        };
        validate_candidate(cfg, output, "export output", kind_name)?;
    }
    if let Verb::Custom { name, args } = verb {
        validate_standard_site_boundary(name, args)?;
        if name == "init" {
            validate_custom_init_targets(cfg, args)?;
        }
        validate_custom_outputs(cfg, args)?;
        validate_profile_declared_outputs(cfg, name, args, ProfileOutputScope::Explicit)?;
        validate_default_html_output(cfg, name, args)?;
    }
    if matches!(verb, Verb::Build | Verb::Validate)
        && flag_value(args, oracle_profile_flag()?).is_some()
    {
        let (name, flags) = args.split_first().expect("typed verb has a name");
        validate_profile_declared_outputs(cfg, name, flags, ProfileOutputScope::Managed)?;
    } else if matches!(verb, Verb::Build) {
        validate_candidate(cfg, "dist", "build output", "html")?;
    }
    Ok(())
}
