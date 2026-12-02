use super::*;

impl Workbench {
    /// Register an explicit operation before its worker can report. Re-registering
    /// a live operation is idempotent; a closed or retired operation never revives.
    pub fn register_status_operation(
        &mut self,
        operation: StatusOperation,
        scope: StatusOperationScope,
    ) -> bool {
        self.chrome.register_status_operation(operation, scope)
    }

    /// Mark that a workspace-generation foreground operation is starting even
    /// when its first visible notice will be engine evidence rather than progress.
    pub fn begin_status_operation(&mut self) -> StatusOperation {
        self.chrome.begin_status_operation()
    }

    /// Mark a shell-scoped operation whose worker intentionally survives a
    /// workspace switch.
    pub fn begin_shell_status_operation(&mut self) -> StatusOperation {
        self.chrome.begin_shell_status_operation()
    }

    /// Present a classified status notice under the operation state machine
    /// documented in [`crate::status`]. Returns whether the visible status changed.
    pub fn set_status_notice(&mut self, notice: StatusNotice) -> bool {
        self.chrome.set_status_notice(notice)
    }

    /// [`set_status_notice`] with the kind and text separate.
    pub fn set_status_kind(&mut self, kind: StatusKind, text: impl Into<String>) -> bool {
        self.chrome.set_status_kind(kind, text)
    }

    /// Apply a product/machinery status intent emitted while handling one
    /// causal operation. Immediate command statuses stay untagged; statuses
    /// belonging to the operation carry its token.
    pub(crate) fn apply_operation_intent(&mut self, intent: Intent, operation: StatusOperation) {
        match intent {
            Intent::Outcome(text) => {
                // An outcome the user asked for is a fact the shell owes
                // them. When its operation is already retired — a workspace
                // switch or reopen ended that generation mid-flight — the
                // same product text still leads as an immediate outcome
                // rather than degrading into bookkeeping or vanishing.
                if self.chrome.live_operation(operation) {
                    self.set_status_notice(StatusNotice::operation_outcome(operation, text));
                } else {
                    self.set_status_notice(StatusNotice::outcome(text));
                }
            }
            Intent::Progress(text) => {
                self.set_status_notice(StatusNotice::operation_progress(operation, text));
            }
            Intent::EngineEvidence(text) => {
                self.set_status_notice(StatusNotice::operation_evidence(operation, text));
            }
            other => self.apply(other),
        }
    }

    /// Convenience for a completed user-requested operation.
    pub fn outcome_status(&mut self, text: impl Into<String>) -> bool {
        self.chrome.outcome_status(text)
    }

    /// Convenience for foreground operation progress.
    pub fn progress_status(&mut self, text: impl Into<String>) -> bool {
        self.chrome.progress_status(text)
    }

    /// Convenience for ambient refresh/presentation bookkeeping.
    pub fn bookkeeping_status(&mut self, text: impl Into<String>) -> bool {
        self.chrome.bookkeeping_status(text)
    }

    /// Convenience for machinery evidence that Activity also carries.
    pub fn evidence_status(&mut self, text: impl Into<String>) -> bool {
        self.chrome.evidence_status(text)
    }

    /// Dismiss the visible toast. This is presentation only: it neither
    /// cancels nor closes the operation that produced the notice.
    pub fn clear_status(&mut self) -> bool {
        self.chrome.clear_status()
    }

    /// Advance the status toast's lifetime at frame time `now`.
    pub fn tick_status(&mut self, now: f64) -> (bool, Option<f64>) {
        self.chrome.tick_status(now)
    }
}
