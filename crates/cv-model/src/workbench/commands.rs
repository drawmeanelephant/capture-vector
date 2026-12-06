use super::{ShellRequest, Workbench};
use crate::command::{CommandAction, CommandSpec, Intent};
use crate::modules::activity;
use crate::new_workspace;
use crate::theme::Mode;
use crate::windows::WindowId;
use cv_core::events::shell::DegradedReason;

impl Workbench {
    pub fn commands(&self) -> Vec<CommandSpec> {
        let mut out = vec![
            CommandSpec::new("shell.palette", "Command palette").chord("mod+k"),
            CommandSpec::new("shell.theme.toggle", "Toggle light/dark theme"),
            CommandSpec::new("shell.motion.toggle", "Toggle reduced motion"),
            CommandSpec::new("shell.inspector.toggle", "Toggle inspector").chord("mod+i"),
            CommandSpec::new("shell.debug.windows", "Toggle window debug info"),
            CommandSpec::new(
                "shell.window.companion",
                "Open selection in companion window",
            )
            .chord("enter"),
            CommandSpec::new("shell.window.close-companions", "Close companion windows"),
            CommandSpec::new("shell.degraded.dismiss", "Dismiss degraded banner"),
            CommandSpec::new("shell.watch.restart", "Restart watch (reopen workspace)"),
            CommandSpec::new("shell.follow", "Open linked noun").chord("mod+o"),
            CommandSpec::new("shell.workspace.open", "Open workspace…").chord("mod+shift+o"),
            CommandSpec::new("shell.doctor", "Open Doctor"),
            CommandSpec::new(new_workspace::NEW, "New workspace…")
                .chord("mod+shift+n")
                .disabled(self.archetypes.as_ref().err().cloned())
                .disabled_action(
                    self.archetypes
                        .as_ref()
                        .err()
                        .map(|_| CommandAction::new("Open Doctor", "shell.doctor")),
                ),
        ];
        // Offered only while the banner it backs is up; a live watch
        // needs no restart and the palette stays honest.
        if self.app.degraded == Some(DegradedReason::WatchDead) {
            out.push(CommandSpec::new("watch.restart", "Restart watch"));
        }
        if !self.session.recent.is_empty() {
            out.push(CommandSpec::new(
                crate::dialog::RECENT,
                "Open recent workspace…",
            ));
        }
        if matches!(
            self.app.degraded,
            Some(DegradedReason::InitialBuildFailed { .. })
        ) {
            out.push(CommandSpec::new(
                "shell.degraded.reveal",
                "Show the failed build's diagnostic",
            ));
        }
        if self.empty_workspace_recovery_available() {
            out.push(
                CommandSpec::new(new_workspace::NEW_HERE, "New workspace in this folder…")
                    .disabled(self.archetypes.as_ref().err().cloned())
                    .disabled_action(
                        self.archetypes
                            .as_ref()
                            .err()
                            .map(|_| CommandAction::new("Open Doctor", "shell.doctor")),
                    ),
            );
        }
        for (i, p) in self.session.recent.iter().enumerate() {
            out.push(CommandSpec::new(
                format!("shell.workspace.recent.{i}"),
                format!("Open recent workspace: {}", p.display()),
            ));
        }
        for (i, m) in self.registry.iter().enumerate() {
            let s = m.spec();
            let lane_commands = self
                .registry
                .entry(i)
                .and_then(|entry| entry.command_catalog())
                .map(|port| port.commands())
                .unwrap_or_default();
            if s.slot == crate::module::Slot::Utility {
                out.extend(lane_commands);
                continue;
            }
            let mut c =
                CommandSpec::new(format!("shell.goto.{}", s.id), format!("Go to {}", s.title));
            // Utilities stay off the number row so a workspace and the
            // fixture demo (which adds Demo) number the same modules.
            if i < 9 && s.slot != crate::module::Slot::Utilities {
                c = c.chord(&format!("mod+{}", i + 1));
            }
            out.push(c);
            out.extend(lane_commands);
        }
        let active = self.registry.get(self.active).map(|m| m.spec().id);
        out.sort_by_key(|c| blank_command_key(c, active));
        out
    }

    pub fn run_command(&mut self, id: &str) {
        match id {
            "shell.palette" => self.palette.toggle(),
            "shell.theme.toggle" => self.set_mode(match self.theme.mode {
                Mode::Dark => Mode::Light,
                Mode::Light => Mode::Dark,
            }),
            "shell.motion.toggle" => self.set_reduced_motion(!self.theme.motion.reduced),
            "shell.inspector.toggle" => self.inspector_open = !self.inspector_open,
            "shell.debug.windows" => self.debug_windows = !self.debug_windows,
            "shell.window.companion" => {
                if let Some(key) = self.selected_key().map(str::to_string) {
                    self.apply(Intent::OpenCompanion { key });
                }
            }
            "shell.window.close-companions" => {
                let ids: Vec<WindowId> = self.windows.companions.iter().map(|c| c.id).collect();
                for w in ids {
                    self.close_window(w, false);
                }
            }
            "shell.degraded.dismiss" => self.apply(Intent::Recover),
            "shell.degraded.reveal" => self.reveal_degraded_cause(),
            "shell.follow" => self.follow_link(),
            "shell.doctor" => self.open_doctor(),
            // Reopening the workspace is the restart: `open_workspace`
            // stops the dead handle and respawns the engine boot thread,
            // and the next `WatchSessionStarted` clears `WatchDead`.
            "watch.restart" => match &self.session.workspace {
                Some(p) => self.requests.push(ShellRequest::OpenWorkspace(p.clone())),
                None => {
                    self.outcome_status("no workspace open");
                }
            },
            "shell.workspace.open" => self.requests.push(ShellRequest::PickWorkspace),
            new_workspace::NEW => self.new_workspace(),
            new_workspace::NEW_HERE => self.new_workspace_here(),
            crate::dialog::RECENT => self.choose_recent(),
            // Reopening the open workspace starts a new watch and rearms recovery.
            "shell.watch.restart" => match self.session.workspace.clone() {
                Some(root) => self.requests.push(ShellRequest::OpenWorkspace(root)),
                None => {
                    self.outcome_status("no workspace is open; open one to start a watch");
                }
            },
            _ => {
                if let Some(i) = id.strip_prefix("shell.workspace.recent.") {
                    match i
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| self.session.recent.get(i))
                    {
                        Some(p) => self.requests.push(ShellRequest::OpenWorkspace(p.clone())),
                        None => {
                            self.outcome_status(format!("unknown command {id}"));
                        }
                    }
                    return;
                }
                if let Some(target) = id.strip_prefix("shell.goto.") {
                    if let Some(i) = self.registry.index_of(target) {
                        self.activate(i);
                    }
                    return;
                }
                let module = id.split('.').next().unwrap_or_default();
                let Some(i) = self.registry.index_of(module) else {
                    self.outcome_status(format!("unknown command {id}"));
                    return;
                };
                // Re-resolve the selection so the module acts on what is
                // selected now, not on a noun it resolved earlier. A
                // utility module's verbs act on the active selection.
                let utility = self
                    .registry
                    .get(i)
                    .is_some_and(|m| m.spec().slot == crate::module::Slot::Utility);
                if i == self.active || utility {
                    let key = self.selected_key().map(str::to_string);
                    if let Some(port) = self.registry.entry_mut(i).and_then(|m| m.selection_input())
                    {
                        port.select(key.as_deref());
                    }
                }
                let intents = self
                    .registry
                    .entry_mut(i)
                    .and_then(|m| m.command_handler().map(|port| port.run(id)))
                    .unwrap_or_default();
                for it in intents {
                    self.apply(it);
                }
                self.bump_list_revision();
                if i == self.active {
                    self.revalidate_selection();
                }
            }
        }
    }

    /// Select, in Activity, the diagnostic a failed initial build names.
    fn reveal_degraded_cause(&mut self) {
        let Some(DegradedReason::InitialBuildFailed { code, message }) = &self.app.degraded else {
            self.outcome_status("no failed build to show");
            return;
        };
        let title = activity::diagnostic_title(code, message);
        let key = self
            .registry
            .index_of(activity::ID)
            .and_then(|i| self.registry.get(i))
            .and_then(|m| {
                (0..m.list_len(None))
                    .map(|i| m.row(None, i))
                    .find(|r| r.title == title)
            })
            .map(|r| r.key);
        match key {
            Some(key) => self.apply(Intent::Reveal {
                module: activity::ID.into(),
                key,
                nav: None,
            }),
            None => {
                self.outcome_status(format!("{code} is not in Activity"));
            }
        }
    }

    /// Consume a queued index-rebuild maintenance request. The
    /// composition root uses it while reopening the same workspace.
    pub fn take_index_rebuild_request(&mut self) -> bool {
        std::mem::take(&mut self.session.index_rebuild_requested)
    }
}

/// The module a command belongs to for palette inventory purposes. The
/// navigation verb for a lane is affine with that lane even though its
/// namespace is `shell`.
fn command_module(id: &str) -> &str {
    id.strip_prefix("shell.goto.")
        .unwrap_or_else(|| id.split('.').next().unwrap_or(id))
}

/// Lifecycle rank inside a relevance tier: primary create/run/publish
/// verbs first, ordinary verbs next, maintenance after them, and
/// cancellation/destructive inventory last. Ids are the stable command
/// contract, so this classification is centralized rather than a drawing
/// trick in the widget.
fn lifecycle_rank(id: &str) -> u8 {
    let mut parts = id
        .split('.')
        .skip(1)
        .flat_map(|part| part.split(['_', '-']));
    let mut primary = false;
    let mut maintenance = false;
    let mut cancellation = false;
    for part in parts.by_ref() {
        primary |= matches!(
            part,
            "new"
                | "capture"
                | "run"
                | "preflight"
                | "approve"
                | "dispatch"
                | "adopt"
                | "build"
                | "validate"
                | "check"
                | "create"
                | "promote"
                | "file"
                | "open"
        );
        maintenance |= matches!(
            part,
            "refresh"
                | "reload"
                | "restart"
                | "rebuild"
                | "clear"
                | "snooze"
                | "wontfix"
                | "reconcile"
                | "defer"
                | "reopen"
                | "review"
                | "fix"
        );
        cancellation |= matches!(
            part,
            "cancel" | "delete" | "discard" | "close" | "dismiss" | "archive"
        );
    }
    if cancellation {
        3
    } else if maintenance {
        2
    } else if primary {
        0
    } else {
        1
    }
}

/// Blank-query inventory order: the active module leads, availability is
/// next so actionable commands in that module lead its disabled inventory,
/// then lifecycle rank and id make the order deterministic.
fn blank_command_key(c: &CommandSpec, active: Option<&str>) -> (u8, u8, u8, String) {
    let disabled = u8::from(c.disabled.is_some());
    let inactive = u8::from(active.is_some_and(|active| command_module(&c.id) != active));
    (inactive, disabled, lifecycle_rank(&c.id), c.id.clone())
}
