//! Page-identity maintenance performed while live disk truth is scanned.
//! Keeping this in one small module keeps the mutation rules auditable:
//! prepare outside the scheduler write lock, install inside it, and never
//! manufacture provenance continuity for an ambiguous path.

use super::Scheduler;
use crate::snapshot::{regular_source_with_fingerprint, workspace_snapshot};
use cv_core::engine::{Engine, Fingerprint, PageDraft, WriteOutcome};
use cv_core::events::pages::PagesEvent;
use cv_engine::ProcessEngine;
use cv_model::module::PageRecord;
use cv_model::modules::pages::ensure_id;
use cv_model::workbench::{FnEffect, Inbound, Inbox};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

fn workspace_page_path(input: &str, page: &str) -> String {
    match input {
        "" | "." => page.into(),
        input => format!("{}/{page}", input.trim_end_matches('/')),
    }
}

/// One system-controlled write an open editor may need to reconcile.
#[derive(Clone)]
struct IdentityWrite {
    path: String,
    body: String,
    base: Fingerprint,
    fingerprint: Fingerprint,
}

#[derive(Default)]
struct IdentityAdoption {
    pinned: Vec<cv_core::id::StableId>,
    writes: Vec<IdentityWrite>,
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
                path: rel.clone(),
                body: pinned.clone(),
                base: Some(base),
            };
            match current.write_content(&draft, Some(base)) {
                Ok(WriteOutcome::Written { fingerprint }) => {
                    out.pinned.push(cv_core::id::StableId(id));
                    out.writes.push(IdentityWrite {
                        path: rel,
                        body: pinned,
                        base,
                        fingerprint,
                    });
                }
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

/// Hand system writes to the UI thread, where editor sessions live. The
/// effect is queued before the post-adoption rescan so a boot-time editor
/// spends as little time as possible holding the pre-pin fingerprint.
fn queue_editor_reconciliation(inbox: &Inbox, root: &Path, writes: &[IdentityWrite]) {
    if writes.is_empty() {
        return;
    }
    let root = root.to_path_buf();
    let writes = writes.to_vec();
    inbox.send(Inbound::Effect(Box::new(FnEffect::new(move |_| {
        for write in writes {
            crate::editor::reconcile_system_write(
                &root,
                &write.path,
                &write.body,
                write.base,
                write.fingerprint,
            );
        }
    }))));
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
    queue_editor_reconciliation(inbox, engine.root(), &adoption.writes);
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
    use cv_model::module::Registry;
    use cv_model::workbench::Workbench;
    use cv_ui_editor::save::{FsWriter, SaveStatus, save_blocking};
    use std::path::Path;
    use std::sync::Arc;

    fn write_capable_engine(root: &Path) -> (Arc<ProcessEngine>, Scheduler) {
        let engine = Arc::new(ProcessEngine::with_report(
            EngineConfig::new(root),
            EngineIdentity {
                source: EngineSource::Path,
                path: root.join("boris"),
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
        let sched = EngineScheduler::new(engine.clone(), SeatPolicy::StopWatch);
        (engine, sched)
    }

    #[test]
    fn identity_adoption_writes_the_effective_fallback_id_verbatim() {
        let root = tempfile::tempdir().unwrap();
        let page = root.path().join("content/guides/getting-started.md");
        std::fs::create_dir_all(page.parent().unwrap()).unwrap();
        std::fs::write(&page, "---\ntitle: Getting Started\n---\nBody\n").unwrap();
        let (engine, sched) = write_capable_engine(root.path());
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

    const BOOT_PAGE: &str = "content/index.md";
    const BOOT_SOURCE: &str = "---\ntitle: Home\n---\nBody\n";

    fn boot_page_workspace() -> (tempfile::TempDir, Arc<ProcessEngine>, Scheduler) {
        let root = tempfile::tempdir().unwrap();
        let page = root.path().join(BOOT_PAGE);
        std::fs::create_dir_all(page.parent().unwrap()).unwrap();
        std::fs::write(&page, BOOT_SOURCE).unwrap();
        let (engine, sched) = write_capable_engine(root.path());
        (root, engine, sched)
    }

    fn open_boot_page(wb: &mut Workbench, root: &Path) -> cv_ui_editor::BufferId {
        crate::editor::open_page(wb, root, BOOT_PAGE).unwrap();
        let ses = cv_widgets::editor::host::session();
        ses.borrow().find(BOOT_PAGE).unwrap()
    }

    fn scan_and_drain(sched: &Scheduler, wb: &mut Workbench) {
        scan_disk_truth(sched, &wb.inbox(), &AtomicU64::new(1));
        wb.drain();
    }

    fn save_buffer(root: &Path, id: cv_ui_editor::BufferId) -> SaveStatus {
        let ses = cv_widgets::editor::host::session();
        let ticket = ses.borrow_mut().begin_save(id).unwrap();
        let result = save_blocking(&FsWriter::new(root), &ticket);
        ses.borrow_mut()
            .finish_save(id, &ticket, result)
            .cloned()
            .unwrap()
    }

    #[test]
    fn identity_pinning_reconciles_a_clean_open_editor_so_the_next_edit_saves() {
        let (root, _engine, sched) = boot_page_workspace();
        let mut wb = Workbench::new(Registry::with_all());
        let id = open_boot_page(&mut wb, root.path());

        scan_and_drain(&sched, &mut wb);

        let ses = cv_widgets::editor::host::session();
        let len = {
            let ses = ses.borrow();
            let buffer = &ses.get(id).unwrap().buffer;
            assert!(!buffer.is_dirty());
            assert!(buffer.text().contains("id: \"index\""), "{}", buffer.text());
            buffer.len_bytes()
        };
        ses.borrow_mut()
            .get_mut(id)
            .unwrap()
            .buffer
            .insert(len, "typed after pinning\n")
            .unwrap();

        let status = save_buffer(root.path(), id);

        assert!(matches!(status, SaveStatus::Saved { .. }), "{status:?}");
        let disk = std::fs::read_to_string(root.path().join(BOOT_PAGE)).unwrap();
        assert!(disk.contains("id: \"index\""), "{disk}");
        assert!(disk.contains("typed after pinning"), "{disk}");
    }

    #[test]
    fn an_external_write_after_identity_pinning_still_conflicts_the_open_editor() {
        let (root, _engine, sched) = boot_page_workspace();
        let mut wb = Workbench::new(Registry::with_all());
        let id = open_boot_page(&mut wb, root.path());
        scan_disk_truth(&sched, &wb.inbox(), &AtomicU64::new(1));
        let disk = root.path().join(BOOT_PAGE);
        let pinned = std::fs::read_to_string(&disk).unwrap();
        std::fs::write(&disk, format!("{pinned}\nchanged externally\n")).unwrap();

        wb.drain();

        let ses = cv_widgets::editor::host::session();
        let len = {
            let ses = ses.borrow();
            let buffer = &ses.get(id).unwrap().buffer;
            assert!(buffer.text().contains("id: \"index\""), "{}", buffer.text());
            assert!(!buffer.text().contains("changed externally"));
            buffer.len_bytes()
        };
        ses.borrow_mut()
            .get_mut(id)
            .unwrap()
            .buffer
            .insert(len, "typed after the external change\n")
            .unwrap();

        let status = save_buffer(root.path(), id);

        assert!(matches!(status, SaveStatus::Conflict { .. }), "{status:?}");
        let disk = std::fs::read_to_string(disk).unwrap();
        assert!(disk.contains("changed externally"), "{disk}");
        assert!(!disk.contains("typed after the external change"), "{disk}");
    }

    #[test]
    fn a_stale_identity_reconciliation_does_not_roll_back_a_newer_clean_reload() {
        let (root, _engine, sched) = boot_page_workspace();
        let mut wb = Workbench::new(Registry::with_all());
        let id = open_boot_page(&mut wb, root.path());
        scan_disk_truth(&sched, &wb.inbox(), &AtomicU64::new(1));
        let disk = root.path().join(BOOT_PAGE);
        let pinned = std::fs::read_to_string(&disk).unwrap();
        std::fs::write(&disk, format!("{pinned}\nchanged externally\n")).unwrap();

        crate::editor::open_page(&mut wb, root.path(), BOOT_PAGE).unwrap();
        wb.drain();

        let ses = cv_widgets::editor::host::session();
        let len = {
            let ses = ses.borrow();
            let buffer = &ses.get(id).unwrap().buffer;
            assert!(buffer.text().contains("id: \"index\""), "{}", buffer.text());
            assert!(
                buffer.text().contains("changed externally"),
                "{}",
                buffer.text()
            );
            buffer.len_bytes()
        };
        ses.borrow_mut()
            .get_mut(id)
            .unwrap()
            .buffer
            .insert(len, "typed after the reload\n")
            .unwrap();

        let status = save_buffer(root.path(), id);

        assert!(matches!(status, SaveStatus::Saved { .. }), "{status:?}");
        let disk = std::fs::read_to_string(disk).unwrap();
        assert!(disk.contains("changed externally"), "{disk}");
        assert!(disk.contains("typed after the reload"), "{disk}");
    }

    #[test]
    fn identity_pinning_never_reloads_over_a_dirty_open_editor() {
        let (root, _engine, sched) = boot_page_workspace();
        let mut wb = Workbench::new(Registry::with_all());
        let id = open_boot_page(&mut wb, root.path());
        let ses = cv_widgets::editor::host::session();
        ses.borrow_mut()
            .get_mut(id)
            .unwrap()
            .buffer
            .insert(0, "dirty user edit\n")
            .unwrap();

        scan_and_drain(&sched, &mut wb);

        let buffer = ses.borrow();
        let entry = buffer.get(id).unwrap();
        assert!(entry.buffer.is_dirty());
        assert!(entry.buffer.text().starts_with("dirty user edit\n"));
        assert!(!entry.buffer.text().contains("id: \"index\""));
        drop(buffer);
        let disk = std::fs::read_to_string(root.path().join(BOOT_PAGE)).unwrap();
        assert!(disk.contains("id: \"index\""), "{disk}");
        assert!(!disk.contains("dirty user edit"), "{disk}");
    }
}
