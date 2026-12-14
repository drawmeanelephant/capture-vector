//! Viewport delegation from the shell state to the active module.

use super::Workbench;
use crate::viewport::{ViewportInput, ViewportInputOutcome, ViewportModel};

impl Workbench {
    /// Whether the active module/nav renders a bounded spatial viewport in
    /// place of the generic reading pane.
    pub fn has_active_viewport(&self) -> bool {
        self.registry
            .entry(self.active)
            .and_then(|m| m.viewport())
            .is_some_and(|port| port.has_viewport(self.active_nav()))
    }

    /// The already-culled viewport projection for the active module/nav.
    pub fn active_viewport(&self) -> Option<ViewportModel> {
        self.registry
            .entry(self.active)
            .and_then(|m| m.viewport())
            .and_then(|port| port.viewport(self.active_nav()))
    }

    /// Route canvas input to the active module. The nav key is cloned before
    /// the mutable module lookup; nav strings are small and stable per frame.
    pub fn viewport_input(&mut self, input: ViewportInput) -> ViewportInputOutcome {
        let nav = self.active_nav().map(str::to_string);
        let outcome = self
            .registry
            .entry_mut(self.active)
            .and_then(|m| {
                m.viewport_input()
                    .map(|port| port.viewport_input(nav.as_deref(), input))
            })
            .unwrap_or(ViewportInputOutcome::Unchanged);
        if let ViewportInputOutcome::SelectRow(i) = outcome {
            self.select_row(i);
        } else if outcome.invalidates_list_identity() {
            self.bump_list_revision();
            self.reclamp_rows();
        }
        outcome
    }
}
