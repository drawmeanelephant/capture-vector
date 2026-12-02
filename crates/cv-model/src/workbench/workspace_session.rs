//! Open workspace identity and owned live resources.

use crate::dialog::SecretPort;
use crate::workspace_key::WorkspaceKey;
use cv_core::engine::WatchHandle;
use cv_core::store::Store;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// State and resources bound to the currently open workspace. The values
/// remain public within the model crate because dialogs and command routing
/// are part of the same composition boundary; ownership is concentrated
/// here rather than spread across `Workbench` fields.
pub struct WorkspaceSession {
    pub workspace: Option<PathBuf>,
    pub workspace_opened_empty: bool,
    pub workspace_key: Option<WorkspaceKey>,
    pub recent: Vec<PathBuf>,
    store: Option<Box<dyn Store>>,
    pub(crate) secrets: Option<Box<dyn SecretPort>>,
    watch: Option<Box<dyn WatchHandle>>,
    /// Requested by RebuildIndexes intent; consumed by app shell.
    pub index_rebuild_requested: bool,
    open_gen: Arc<AtomicU64>,
}

impl WorkspaceSession {
    pub(crate) fn new() -> Self {
        Self {
            workspace: None,
            workspace_opened_empty: false,
            workspace_key: None,
            recent: Vec::new(),
            store: None,
            secrets: None,
            watch: None,
            index_rebuild_requested: false,
            open_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The open workspace's display name for shell chrome (status bar,
    /// window title): the root folder's last component, or the whole path
    /// for roots with no file-name component (`/`, `C:\`). `None` while
    /// no workspace is open.
    pub fn workspace_name(&self) -> Option<String> {
        let root = self.workspace.as_ref()?;
        Some(
            root.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| root.display().to_string()),
        )
    }

    /// Mint the next `open_workspace` generation. The caller thread bumps
    /// it before spawning the preparation worker; a prepared-but-unapplied
    /// older generation drops rather than overwriting a newer open.
    pub fn next_open_gen(&self) -> u64 {
        self.open_gen.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Whether `generation` is still the newest open request on this shell.
    pub fn open_current(&self, generation: u64) -> bool {
        self.open_gen.load(Ordering::SeqCst) == generation
    }

    /// The counter a preparation worker or parked-state staleness check
    /// reads; `open_current` is the same predicate on the shell side.
    pub fn open_gen_shared(&self) -> Arc<AtomicU64> {
        self.open_gen.clone()
    }

    pub(crate) fn install_store(&mut self, store: Box<dyn Store>) {
        self.store = Some(store);
    }

    pub(crate) fn store(&self) -> Option<&dyn Store> {
        self.store.as_deref()
    }

    pub(crate) fn attach_watch(&mut self, h: Box<dyn WatchHandle>) {
        self.watch = Some(h);
    }

    pub(crate) fn replace_watch(&mut self, h: Box<dyn WatchHandle>) {
        self.stop_watch();
        self.watch = Some(h);
    }

    pub(crate) fn clear_watch_if(&mut self, session: &cv_core::events::SessionId) {
        if self.watch.as_ref().is_some_and(|h| h.session() == session) {
            self.watch = None;
        }
    }

    pub(crate) fn stop_watch(&mut self) {
        if let Some(mut h) = self.watch.take() {
            h.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_generations_are_monotonic_and_only_the_newest_is_current() {
        let session = WorkspaceSession::new();
        let first = session.next_open_gen();
        let second = session.next_open_gen();

        assert!(second > first);
        assert!(!session.open_current(first));
        assert!(session.open_current(second));
    }

    #[test]
    fn workspace_name_prefers_the_folder_name_and_falls_back_to_the_root() {
        let mut session = WorkspaceSession::new();
        assert_eq!(session.workspace_name(), None);

        session.workspace = Some(PathBuf::from("/tmp/example-project"));
        assert_eq!(session.workspace_name().as_deref(), Some("example-project"));

        session.workspace = Some(PathBuf::from("/"));
        assert_eq!(session.workspace_name().as_deref(), Some("/"));
    }
}
