//! Page-identity maintenance performed while live disk truth is scanned.
//! Keeping this in one small module keeps the mutation rules auditable:
//! prepare outside the scheduler write lock, install inside it, and never
//! manufacture provenance continuity for an ambiguous path.

use super::Scheduler;
use crate::snapshot::{regular_source_with_fingerprint, workspace_snapshot};
use cv_core::engine::{Engine, PageDraft, WriteOutcome};
use cv_core::events::pages::PagesEvent;
use cv_engine::ProcessEngine;
use cv_model::module::PageRecord;
use cv_model::modules::pages::ensure_id;
use cv_model::workbench::{Inbound, Inbox};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

fn workspace_page_path(input: &str, page: &str) -> String {
    match input {
        "" | "." => page.into(),
        input => format!("{}/{page}", input.trim_end_matches('/')),
    }
}

#[derive(Default)]
struct IdentityAdoption {
    pinned: Vec<cv_core::id::StableId>,
    failures: Vec<(String, String)>,
}

impl IdentityAdoption {
    fn wrote(&self) -> bool {
        !self.pinned.is_empty()
    }
}

fn adoption_entity_ids(root: &Path) -> BTreeSet<String> {
    cv_store::imports::scan_adoptions(root)
        .map(|adoptions| {
            adoptions
                .iter()
                .flat_map(|a| a.pages.iter().map(|p| p.entity_id.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// Make the Boris fallback id explicit so later snapshots can treat it as
/// stable identity. The written id is byte-for-byte the effective id Boris
/// was already deriving, so links, output routes, and rendered semantics do
/// not change; only the identity carrier moves from the path into the page.
/// Every write is fingerprinted through the engine mutation port: external
/// edits win honestly and are retried by a later resync rather than being
/// overwritten.
fn adopt_implicit_page_ids(
    sched: &Scheduler,
    engine: &ProcessEngine,
    pages: &[PageRecord],
) -> IdentityAdoption {
    let mut out = IdentityAdoption::default();
    if !engine.report().caps.writes {
        return out;
    }
    let input = engine.content_input().to_string_lossy().replace('\\', "/");
    // Migration provenance is prior identity evidence. If its entity id is
    // still only path-derived, pinning whatever bytes happen to sit there
    // would manufacture the exact ambiguity provenance is forbidden to
    // resolve. Leave those files untouched; an explicit user/lab-authored
    // id remains the only way they can carry Imported from.
    let provenance_ids = adoption_entity_ids(engine.root());
    let mut prepared = Vec::new();
    for page in pages.iter().filter(|p| !p.explicit_id) {
        if provenance_ids.contains(&page.id) {
            continue;
        }
        let rel = workspace_page_path(&input, &page.path);
        let result = (|| -> Result<Option<(String, cv_core::engine::Fingerprint)>, String> {
            let (text, base) =
                regular_source_with_fingerprint(engine.root(), &rel).ok_or_else(|| {
                    "the source is unavailable or changed while it was being read".to_string()
                })?;
            let pinned = ensure_id(&text, &page.id)?;
            Ok((pinned != text).then_some((pinned, base)))
        })();
        match result {
            Ok(Some((pinned, base))) => {
                prepared.push((page.path.clone(), page.id.clone(), rel, pinned, base))
            }
            Ok(None) => {}
            Err(e) => out.failures.push((page.path.clone(), e)),
        }
    }

    // Adoption is maintenance, but it is still workspace mutation. Prepare
    // outside the writer lock, then install the batch inside the same
    // scheduler serialization as page lifecycle and migration adoption.
    // Fingerprints are checked again inside the staged write, so external
    // work that raced preparation refuses honestly instead of being
    // overwritten.
    sched.mutation_batch(|| {
        // Preparation can race an engine refresh. Re-read the current
        // incarnation inside the writer critical section and install only
        // when it is ready and still addresses the same content input; a
        // changed input is converged by the replacement generation's scan.
        let current = sched.engine();
        if sched.readiness().is_err()
            || !current.report().caps.writes
            || current.content_input() != engine.content_input()
        {
            return;
        }
        // The migration batch that creates an adoption record is serialized
        // against this write batch, but the scan that prepared these writes
        // was not. Re-read the evidence here so a record committed while we
        // waited cannot have its ambiguous fallback pinned behind its back.
        let provenance_ids = adoption_entity_ids(current.root());
        for (page_path, id, rel, pinned, base) in prepared {
            if provenance_ids.contains(&id) {
                continue;
            }
            let draft = PageDraft {
                path: rel,
                body: pinned,
                base: Some(base),
            };
            match current.write_content(&draft, Some(base)) {
                Ok(WriteOutcome::Written { .. }) => out.pinned.push(cv_core::id::StableId(id)),
                Ok(WriteOutcome::StaleBase { .. }) => out.failures.push((
                    page_path,
                    "changed on disk while its identity was being pinned".into(),
                )),
                Err(e) => out.failures.push((page_path, e.to_string())),
            }
        }
    });
    out
}

fn report_identity_adoption(inbox: &Inbox, adoption: IdentityAdoption) {
    if !adoption.pinned.is_empty() {
        inbox.send(Inbound::Pages(PagesEvent::IdentitiesPinned {
            pages: adoption.pinned,
        }));
    }
    for (path, message) in adoption.failures {
        inbox.send(Inbound::Pages(PagesEvent::Failed {
            verb: "identity pinning".into(),
            path,
            message,
        }));
    }
}

pub(super) fn scan_disk_truth(sched: &Scheduler, inbox: &Inbox, epoch: &AtomicU64) {
    let engine = sched.engine();
    let _ = engine.disk_truth();
    let n = epoch.fetch_add(1, Ordering::SeqCst) + 1;
    let compiler = || Some(engine.identity().version.clone());
    let scanned = workspace_snapshot(engine.root(), engine.html_dir(), compiler(), n);
    let adoption = adopt_implicit_page_ids(sched, &engine, &scanned.pages);
    let snap = if adoption.wrote() {
        // Publish only the converged post-adoption projection. The write
        // itself may also wake Boris; that later resync is idempotent.
        workspace_snapshot(engine.root(), engine.html_dir(), compiler(), n)
    } else {
        scanned
    };
    inbox.send(Inbound::Snapshot(snap));
    report_identity_adoption(inbox, adoption);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::Scheduler;
    use cv_core::engine::BORIS_PIN;
    use cv_core::engine::{EngineCaps, EngineSource};
    use cv_engine::locate::EngineIdentity;
    use cv_engine::probe::{CapabilityReport, WatchMode};
    use cv_engine::{EngineConfig, EngineScheduler, SeatPolicy};
    use std::sync::Arc;

    #[test]
    fn identity_adoption_writes_the_effective_fallback_id_verbatim() {
        let root = tempfile::tempdir().unwrap();
        let page = root.path().join("content/guides/getting-started.md");
        std::fs::create_dir_all(page.parent().unwrap()).unwrap();
        std::fs::write(&page, "---\ntitle: Getting Started\n---\nBody\n").unwrap();
        let engine = Arc::new(ProcessEngine::with_report(
            EngineConfig::new(root.path()),
            EngineIdentity {
                source: EngineSource::Path,
                path: root.path().join("boris"),
                version: BORIS_PIN.version.into(),
                vcs_revision: BORIS_PIN.vcs_revision.into(),
                build_info_raw: String::new(),
            },
            CapabilityReport {
                os: std::env::consts::OS.into(),
                caps: EngineCaps {
                    writes: true,
                    ..EngineCaps::default()
                },
                watch_mode: WatchMode::Native,
                evidence: vec![],
            },
        ));
        let sched: Scheduler = EngineScheduler::new(engine.clone(), SeatPolicy::StopWatch);
        let report = adopt_implicit_page_ids(
            &sched,
            &engine,
            &[PageRecord {
                path: "guides/getting-started.md".into(),
                id: "guides/getting-started".into(),
                ..PageRecord::default()
            }],
        );

        assert_eq!(report.failures, Vec::new());
        assert_eq!(
            report.pinned,
            vec![cv_core::id::StableId("guides/getting-started".into())]
        );
        let text = std::fs::read_to_string(&page).unwrap();
        assert!(
            text.contains("\nid: \"guides/getting-started\"\n---\n"),
            "{text}"
        );
    }
}
