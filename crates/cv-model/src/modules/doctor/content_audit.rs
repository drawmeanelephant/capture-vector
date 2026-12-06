//! Content-audit Doctor rows: pinned tool discovery, platform and
//! workspace-shape limits, and read-only evidence health.

use super::{ContentAuditHealth, ContentAuditReportState, ContentAuditState, Facts, Item};
use crate::module::{ReadingLine, Tone};
use cv_core::engine::EngineSource;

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

fn rule_pack_item(h: &ContentAuditHealth) -> Item {
    let mut item = Item::new(
        "content-audit.rule-pack",
        "Generic rule pack",
        h.rule_pack_state
            .clone()
            .unwrap_or_else(|| "unknown".into()),
    );
    if let Some(path) = &h.rule_pack_path {
        item = item.line("path", path.clone());
    }
    if let Some(bytes) = h.rule_pack_bytes {
        item = item.line("bytes", bytes.to_string());
    }
    if let Some(digest) = &h.rule_pack_sha256 {
        item = item.line("sha256", digest.clone());
    }
    if let Some(id) = &h.upstream_rule_pack_id {
        item = item.line("upstream pack", id.clone());
    }
    if let Some(version) = &h.upstream_rule_pack_version {
        item = item.line("upstream version", version.clone());
    }
    if let Some(digest) = &h.upstream_rule_pack_digest {
        item = item.line("upstream digest", digest.clone());
    }
    item.line("generic runs", h.generic_runs.to_string())
        .line("intact generic evidence", h.generic_intact.to_string())
        .say("Capture Vector validates only transport for this file: workspace confinement, regular-file/no-symlink state, byte bound, and exact byte preservation. It does not parse rule semantics; the upstream findings artifact carries the canonical pack identity when a run completes.")
}

fn scale_memory_item() -> Item {
    Item::new(
        "content-audit.scale-memory",
        "Generic scale memory",
        "upstream limitation",
    )
    .tone(Tone::Warn)
    .badge("memory", Tone::Warn)
    .line(
        "measured",
        "457 MiB peak RSS for 2,614 sources / 7.4 MiB corpus / 10,524 findings",
    )
    .line("largest costs", "findings writer ~163 MiB; near-duplicates ~124 MiB")
    .say("At this pin upstream has no documented peak-memory bound for generic mode (upstream issue #59). Treat large generic audits as memory-pressure prone; upstream --run-cost is diagnostic-only evidence, not canonical provenance.")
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

    vec![
        runs,
        latest,
        retention,
        rule_pack_item(h),
        scale_memory_item(),
    ]
}

pub(super) fn content_audit_items(f: &Facts) -> Vec<Item> {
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
