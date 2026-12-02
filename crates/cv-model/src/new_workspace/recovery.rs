use super::NewWorkspace;
use crate::workbench::Workbench;

impl Workbench {
    /// The empty-folder recovery case from issue #266: the opened root was
    /// empty, Boris's initial build failed, and Pages has no page records.
    /// The archetype inventory is deliberately not part of the predicate;
    /// commands and buttons use its error as their disabled reason instead.
    pub fn empty_workspace_recovery_available(&self) -> bool {
        self.session.workspace.is_some()
            && self.session.workspace_opened_empty
            && matches!(
                self.app.degraded,
                Some(cv_core::events::shell::DegradedReason::InitialBuildFailed { .. })
            )
            && self
                .registry
                .index_of(crate::modules::pages::ID)
                .and_then(|i| self.registry.get(i))
                .is_some_and(|m| m.list_len(None) == 0)
    }

    /// `shell.workspace.new-here`: the ordinary form, prefilled so the
    /// empty open folder is the location of the child folder Boris init writes.
    pub(crate) fn new_workspace_here(&mut self) {
        if !self.empty_workspace_recovery_available() {
            self.outcome_status("no empty failed workspace is open");
            return;
        }
        let parent = self
            .session
            .workspace
            .clone()
            .expect("recovery implies a workspace");
        self.open_new_workspace(Some(NewWorkspace {
            parent,
            name: String::new(),
            archetype: String::new(),
        }));
    }
}
