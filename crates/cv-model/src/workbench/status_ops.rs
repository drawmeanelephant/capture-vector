use super::*;

/// Closed operations are retained only as correlation tombstones — a
/// retired token must never revive or accept a late notice. The count is
/// bounded like held-outcome retention so a long session cannot grow the
/// map without limit; mint order is key order, so the oldest closed
/// entries are evicted first.
const MAX_CLOSED_STATUS_OPERATIONS: usize = 64;

impl Workbench {
    /// Evict the oldest closed tombstones beyond
    /// [`MAX_CLOSED_STATUS_OPERATIONS`]. Live operations are never
    /// eviction candidates.
    pub(super) fn bound_status_tombstones(&mut self) {
        let closed = self
            .status_operations
            .values()
            .filter(|state| !state.live)
            .count();
        if closed <= MAX_CLOSED_STATUS_OPERATIONS {
            return;
        }
        let victims: Vec<StatusOperation> = self
            .status_operations
            .iter()
            .filter(|(_, state)| !state.live)
            .take(closed - MAX_CLOSED_STATUS_OPERATIONS)
            .map(|(operation, _)| *operation)
            .collect();
        for operation in victims {
            self.status_operations.remove(&operation);
        }
    }
    /// Register an explicit operation before its worker can report. Re-registering
    /// a live operation is idempotent; a closed or retired operation never revives.
    pub fn register_status_operation(
        &mut self,
        operation: StatusOperation,
        scope: StatusOperationScope,
    ) -> bool {
        if let Some(state) = self.status_operations.get(&operation) {
            return state.live;
        }
        self.status_operations.insert(
            operation,
            StatusOperationState {
                scope,
                identity: StatusOperationIdentity::Explicit,
                live: true,
            },
        );
        true
    }

    fn register_legacy_status_operation(&mut self) -> StatusOperation {
        let operation = StatusOperation::mint();
        self.status_operations.insert(
            operation,
            StatusOperationState {
                scope: StatusOperationScope::Workspace,
                identity: StatusOperationIdentity::Legacy,
                live: true,
            },
        );
        operation
    }

    /// Mark that a workspace-generation foreground operation is starting even
    /// when its first visible notice will be engine evidence rather than progress.
    pub fn begin_status_operation(&mut self) -> StatusOperation {
        let operation = StatusOperation::mint();
        assert!(self.register_status_operation(operation, StatusOperationScope::Workspace));
        operation
    }

    /// Mark a shell-scoped operation whose worker intentionally survives a
    /// workspace switch.
    pub fn begin_shell_status_operation(&mut self) -> StatusOperation {
        let operation = StatusOperation::mint();
        assert!(self.register_status_operation(operation, StatusOperationScope::Shell));
        operation
    }

    fn operation_state(&self, operation: StatusOperation) -> Option<StatusOperationState> {
        self.status_operations.get(&operation).copied()
    }

    fn live_operation(&self, operation: StatusOperation) -> bool {
        self.operation_state(operation)
            .is_some_and(|state| state.live)
    }

    fn newest_live_operation(&self) -> Option<StatusOperation> {
        self.status_operations
            .iter()
            .filter(|(_, state)| state.live)
            .map(|(operation, _)| *operation)
            .next_back()
    }

    fn close_status_operation(&mut self, operation: StatusOperation) -> bool {
        let Some(state) = self.status_operations.get_mut(&operation) else {
            return false;
        };
        if !state.live {
            return false;
        }
        state.live = false;
        self.bound_status_tombstones();
        true
    }

    fn present_status(
        &mut self,
        kind: StatusKind,
        text: String,
        operation: Option<StatusOperation>,
    ) -> bool {
        if self.status == text
            && self.status_kind == Some(kind)
            && self.visible_status_operation == operation
        {
            return false;
        }
        self.status = text;
        self.status_kind = Some(kind);
        self.visible_status_operation = operation;
        true
    }

    fn visible_live_operation(&self) -> Option<StatusOperation> {
        self.visible_status_operation
            .filter(|operation| self.live_operation(*operation))
    }

    fn legacy_progress(&mut self, text: String) -> bool {
        let operation = self
            .visible_status_operation
            .filter(|operation| {
                self.operation_state(*operation).is_some_and(|state| {
                    state.live && state.identity == StatusOperationIdentity::Legacy
                })
            })
            .unwrap_or_else(|| self.register_legacy_status_operation());
        self.present_status(StatusKind::Progress, text, Some(operation))
    }

    fn untagged_outcome(&mut self, text: String) -> bool {
        // Compatibility for the pre-token API: an untagged outcome may complete
        // only the legacy operation created by untagged progress. It can never
        // consume an explicit operation such as workspace opening.
        let legacy = self
            .visible_status_operation
            .filter(|operation| {
                self.operation_state(*operation).is_some_and(|state| {
                    state.live && state.identity == StatusOperationIdentity::Legacy
                })
            })
            .or_else(|| {
                self.status_operations
                    .iter()
                    .filter(|(_, state)| {
                        state.live && state.identity == StatusOperationIdentity::Legacy
                    })
                    .map(|(operation, _)| *operation)
                    .next_back()
            });
        if let Some(operation) = legacy {
            self.close_status_operation(operation);
        }
        self.present_status(StatusKind::Outcome, text, None)
    }

    fn tagged_status_notice(&mut self, notice: StatusNotice, operation: StatusOperation) -> bool {
        if !self.live_operation(operation) {
            return false;
        }
        let kind = notice.kind;
        let terminal = kind == StatusKind::Outcome
            || (kind == StatusKind::EngineEvidence && notice.terminal_evidence);
        if !terminal {
            // The newest live operation owns foreground progress. An operation
            // already on screen may refine its own notice; an older concurrent
            // operation cannot pull focus back from a newer one.
            let foreground = self.newest_live_operation() == Some(operation);
            let visible_same = self.visible_status_operation == Some(operation);
            return (foreground || visible_same)
                && self.present_status(kind, notice.text, Some(operation));
        }

        let newer_live = self
            .status_operations
            .iter()
            .any(|(other, state)| *other > operation && state.live);
        let was_visible = self.visible_status_operation == Some(operation);
        self.close_status_operation(operation);
        let present = match kind {
            // Product outcomes are terminal facts the user asked for. They may
            // overlay another operation's progress, but closing is causal: the
            // other operation remains live and its next notice can return.
            StatusKind::Outcome => true,
            // Machinery evidence is subordinate to a newer live operation unless
            // it completes the operation already on screen.
            StatusKind::EngineEvidence => !newer_live || was_visible,
            StatusKind::Progress | StatusKind::Bookkeeping => false,
        };
        present && self.present_status(kind, notice.text, Some(operation))
    }

    /// Present a classified status notice under the operation state machine
    /// documented in [`crate::status`]. Returns whether the visible status changed.
    pub fn set_status_notice(&mut self, notice: StatusNotice) -> bool {
        if let Some(operation) = notice.operation {
            return self.tagged_status_notice(notice, operation);
        }
        match notice.kind {
            StatusKind::Progress => self.legacy_progress(notice.text),
            StatusKind::Outcome => self.untagged_outcome(notice.text),
            StatusKind::Bookkeeping | StatusKind::EngineEvidence => {
                if self.visible_live_operation().is_some()
                    || self.status_kind == Some(StatusKind::Outcome)
                {
                    return false;
                }
                self.present_status(notice.kind, notice.text, None)
            }
        }
    }

    /// [`set_status_notice`] with the kind and text separate.
    pub fn set_status_kind(&mut self, kind: StatusKind, text: impl Into<String>) -> bool {
        self.set_status_notice(StatusNotice::new(kind, text))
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
                if self.live_operation(operation) {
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
        self.set_status_kind(StatusKind::Outcome, text)
    }

    /// Convenience for foreground operation progress.
    pub fn progress_status(&mut self, text: impl Into<String>) -> bool {
        self.set_status_kind(StatusKind::Progress, text)
    }

    /// Convenience for ambient refresh/presentation bookkeeping.
    pub fn bookkeeping_status(&mut self, text: impl Into<String>) -> bool {
        self.set_status_kind(StatusKind::Bookkeeping, text)
    }

    /// Convenience for machinery evidence that Activity also carries.
    pub fn evidence_status(&mut self, text: impl Into<String>) -> bool {
        self.set_status_kind(StatusKind::EngineEvidence, text)
    }

    /// Dismiss the visible toast. This is presentation only: it neither
    /// cancels nor closes the operation that produced the notice.
    pub fn clear_status(&mut self) -> bool {
        let changed = !self.status.is_empty();
        self.status.clear();
        self.status_kind = None;
        self.visible_status_operation = None;
        self.status_clock = None;
        changed
    }

    /// Advance the status toast's lifetime at frame time `now` — the
    /// frame clock `poll` is handed, seconds since the first frame. A
    /// transient status is stamped the first tick it is seen and
    /// dismisses itself once [`STATUS_TOAST_SECS`] have passed; new text
    /// re-stamps. Progress of a live foreground operation is not a
    /// notification and never expires. Returns whether the visible
    /// status changed and, while a transient status remains, the seconds
    /// until it expires so the frame loop can wake at the deadline.
    pub fn tick_status(&mut self, now: f64) -> (bool, Option<f64>) {
        if self.status.is_empty() || self.visible_live_operation().is_some() {
            self.status_clock = None;
            return (false, None);
        }
        let shown = match &self.status_clock {
            Some((at, text)) if *text == self.status => *at,
            _ => {
                self.status_clock = Some((now, self.status.clone()));
                now
            }
        };
        let remaining = STATUS_TOAST_SECS - (now - shown);
        if remaining > 0.0 {
            return (false, Some(remaining));
        }
        self.clear_status();
        (true, None)
    }
}
