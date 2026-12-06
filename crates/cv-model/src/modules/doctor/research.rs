//! Research-tool health rows: the pinned Oliver renderer, its discovery
//! evidence, and the truthful recovery path.

use super::{Facts, Item, OLIVER_RECOVERY_COMMAND};
use crate::module::{ReadingLine, Tone};
use crate::modules::research::OliverState;
use cv_core::engine::EngineSource;

/// Whether the Oliver renderer this window uses is the pinned one:
/// `None` when no gate has run yet.
pub fn oliver_pin_matches(f: &Facts) -> Option<bool> {
    match &f.oliver.state {
        OliverState::Located { .. } => Some(true),
        OliverState::Mismatch { .. } | OliverState::Invalid { .. } => Some(false),
        _ => None,
    }
}

fn oliver_source_label(s: &EngineSource) -> &'static str {
    match s {
        EngineSource::EnvOverride => "CV_OLIVER_BIN",
        EngineSource::Bundled => "bundled",
        EngineSource::Path => "PATH",
        EngineSource::SiblingCheckout => "sibling checkout",
    }
}

pub(super) fn research_items(f: &Facts) -> Vec<Item> {
    let pin = format!("{} @ {}", f.oliver.pin.version, f.oliver.pin.vcs_revision);
    let state = &f.oliver.state;
    let status = match state {
        OliverState::NoWorkspace => Item::new("research.oliver.status", "Not located yet", "no workspace")
            .tone(Tone::Dim)
            .badge("idle", Tone::Dim)
            .say("No workspace is open, so nothing has looked for Oliver. Research notes remain readable as source until a workspace open locates the renderer."),
        OliverState::Located {
            version_line,
            source,
            path,
        } => Item::new("research.oliver.status", version_line.clone(), source.clone())
            .tone(Tone::Ok)
            .badge("OK", Tone::Ok)
            .line("binary", path.clone())
            .line("pin", pin.clone())
            .say("The renderer passed the exact --version gate against the Oliver pin. Oliver output remains authoritative markup; Capture Vector does not render HTML in-app."),
        OliverState::Absent { searched } => Item::new(
            "research.oliver.status",
            "Oliver not found",
            format!("{} searched", searched.len()),
        )
        .tone(Tone::Error)
        .badge("absent", Tone::Error)
        .say("Research notes stay readable as source. Install the pinned renderer, then reopen the workspace to restore Oliver-backed reading."),
        OliverState::OverrideMissing { path } => {
            Item::new("research.oliver.status", "CV_OLIVER_BIN is not an executable", path.clone())
                .tone(Tone::Error)
                .badge("absent", Tone::Error)
                .say("An explicit override never falls through to another renderer: fix or unset CV_OLIVER_BIN, then reopen the workspace.")
        }
        OliverState::Mismatch {
            found,
            want,
            path,
            source,
        } => Item::new("research.oliver.status", found.clone(), format!("pinned {want}"))
            .tone(Tone::Warn)
            .badge("mismatch", Tone::Warn)
            .line("found", found.clone())
            .line("want", want.clone())
            .line("located via", source.clone())
            .line("binary", path.clone())
            .say("The first existing candidate is gated and never falls through to another renderer. Install the pinned renderer or change the override/search path, then reopen the workspace."),
        OliverState::Invalid { path, raw, source } => {
            Item::new("research.oliver.status", "Invalid Oliver identity", source.clone())
                .tone(Tone::Warn)
                .badge("mismatch", Tone::Warn)
                .line("binary", path.clone())
                .line("--version", raw.clone())
                .line("want", pin.clone())
                .say("The binary answered --version, but not with the pinned Oliver CLI identity. Install the pinned renderer or change the override/search path, then reopen the workspace.")
        }
        OliverState::Failed { error } => Item::new("research.oliver.status", "Oliver gate failed", error.clone())
            .tone(Tone::Error)
            .badge("failed", Tone::Error)
            .line("error", error.clone()),
    };
    let mut out = vec![status];
    if let Some(p) = state.path() {
        out.push(Item::new("research.oliver.path", "Binary", p).path());
    }
    if let OliverState::Located { version_line, .. } = state {
        out.push(Item::new(
            "research.oliver.version",
            "--version",
            version_line.clone(),
        ));
    }
    let mut pin_item = Item::new("research.oliver.pin", "Pin", f.oliver.pin.version.clone())
        .line("revision", f.oliver.pin.vcs_revision.clone())
        .say("The one Oliver renderer this build accepts for Research note reading.");
    pin_item = match oliver_pin_matches(f) {
        Some(true) => pin_item.badge("match", Tone::Ok),
        Some(false) => pin_item.badge("differs", Tone::Warn),
        None => pin_item.badge("unchecked", Tone::Dim),
    };
    out.push(pin_item);

    let mut search = Item::new(
        "research.oliver.search",
        "Search order",
        match f.oliver.candidates.len() {
            0 => "not searched".to_string(),
            1 => "1 candidate".to_string(),
            n => format!("{n} candidates"),
        },
    );
    let used = state.path();
    for (src, p) in &f.oliver.candidates {
        let hit = used == Some(p.as_str());
        search.lines.push(ReadingLine {
            label: Some(
                if hit {
                    "used"
                } else {
                    oliver_source_label(src)
                }
                .into(),
            ),
            text: p.clone(),
            tone: if hit { Tone::Ok } else { Tone::Dim },
            mono: true,
        });
    }
    out.push(search);

    out.push(
        Item::new(
            "research.oliver.recovery",
            "Recovery",
            if state.needs_recovery() {
                "action available"
            } else {
                "not needed"
            },
        )
        .tone(if state.needs_recovery() {
            Tone::Warn
        } else {
            Tone::Dim
        })
        .line("command", OLIVER_RECOVERY_COMMAND)
        .say("In a Capture Vector source checkout, run the exact command above. It clones or reuses the pinned Oliver tag, refuses local edits, builds it with Zig 0.17.x, gates the result, and stages it under vendor/engines for release packaging.")
        .say("That fetch/build command does not alter process discovery by itself: launch with CV_OLIVER_BIN pointing at the staged pinned binary, or put that binary on PATH, then reopen the workspace. An explicit CV_OLIVER_BIN override that is wrong must be fixed or unset first.")
        .say("Packaged release layouts already include engines/oliver. There is no packaged in-place repair command; reinstall the package if that file is absent. Run Copy Oliver recovery command from the palette to copy only the source-checkout command.")
    );
    out
}
