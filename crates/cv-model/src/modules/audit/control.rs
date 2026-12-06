//! User-facing content-audit run control and latest-evidence presentation.
//!
//! This module projects shell/store evidence into Audit rows and palette
//! commands. It does not spawn processes, parse policy schema, or reinterpret
//! upstream report semantics.

use super::*;
use crate::command::CommandAction;

impl AuditModule {
    pub(super) fn control_row(&self) -> RowModel {
        let unavailable = self.run_unavailable();
        let running = self.running.as_ref();
        let (title, detail, chip, tone) = if let Some(job) = running {
            (
                format!("content audit {} is running", job.run_id),
                "cancel from the command palette; evidence is written under .cv/content-audit/"
                    .into(),
                Chip::new("running", Tone::Warn),
                Tone::Warn,
            )
        } else if let Some(why) = unavailable {
            (
                "content audit unavailable".into(),
                why,
                Chip::new("unavailable", Tone::Dim),
                Tone::Dim,
            )
        } else {
            (
                "run content audit".into(),
                format!(
                    "policy ready at {POLICY_PATH}; findings remain advisory and never block publish"
                ),
                Chip::new("ready", Tone::Ok),
                Tone::Normal,
            )
        };
        RowModel {
            key: CONTENT_AUDIT_RUN_KEY.into(),
            title,
            detail,
            badge: Some(chip),
            tone,
            rail: (tone != Tone::Normal).then_some(tone),
            path: false,
        }
    }

    pub(super) fn report_row(&self) -> RowModel {
        let Some(latest) = &self.control.latest else {
            return RowModel {
                key: CONTENT_AUDIT_REPORT_KEY.into(),
                title: "no content-audit report".into(),
                detail: "complete a run; a missing or malformed report is never a clean pass"
                    .into(),
                badge: Some(Chip::new("empty", Tone::Dim)),
                tone: Tone::Dim,
                rail: None,
                path: false,
            };
        };
        let degraded = latest.report_state != "intact";
        RowModel {
            key: CONTENT_AUDIT_REPORT_KEY.into(),
            title: format!("latest · {}", latest.run_id),
            detail: if latest.detail.is_empty() {
                format!("{} · {}", latest.terminal, latest.report_state)
            } else {
                latest.detail.clone()
            },
            badge: Some(Chip::new(
                latest.report_state.clone(),
                if degraded { Tone::Warn } else { Tone::Ok },
            )),
            tone: if degraded { Tone::Warn } else { Tone::Normal },
            rail: degraded.then_some(Tone::Warn),
            path: false,
        }
    }

    pub(super) fn control_reading(&self) -> ReadingModel {
        let mut lines = Vec::new();
        let line = |label: &str, text: String| ReadingLine {
            label: Some(label.into()),
            text,
            tone: Tone::Normal,
            mono: false,
        };
        match &self.control.tool {
            ContentAuditToolState::NoWorkspace => {
                lines.push(line("tool", "not located: no workspace is open".into()))
            }
            ContentAuditToolState::Ready { source } => lines.push(line(
                "tool",
                format!("boris-content-audit/0.2.0 ready through {source}"),
            )),
            ContentAuditToolState::Absent { reason } => lines.push(line("tool", reason.clone())),
            ContentAuditToolState::Mismatch { found, want } => {
                lines.push(line("tool", format!("found {found}; pinned {want}")))
            }
            ContentAuditToolState::Failed { reason } => lines.push(line("tool", reason.clone())),
        }
        lines.push(line(
            "policy",
            format!("{} · {:?}", POLICY_PATH, self.policy_status.state),
        ));
        if let Some(job) = &self.running {
            lines.push(line(
                "running",
                format!(
                    "{} · {} collection filter(s)",
                    job.run_id,
                    job.collections.len()
                ),
            ));
        }
        lines.push(ReadingLine {
            label: Some("authority".into()),
            text: CONTENT_AUDIT_AUTHORITY.into(),
            tone: Tone::Dim,
            mono: false,
        });
        ReadingModel {
            title: "Content audit".into(),
            lines,
            breadcrumbs: vec!["Audit".into(), "Content audit".into()],
            markdown: None,
        }
    }

    pub(super) fn report_reading(&self) -> ReadingModel {
        let line = |label: &str, text: String| ReadingLine {
            label: Some(label.into()),
            text,
            tone: Tone::Normal,
            mono: false,
        };
        let Some(latest) = &self.control.latest else {
            return ReadingModel {
                title: "No content-audit report".into(),
                lines: vec![line(
                    "state",
                    "No completed report is known. A zero-population or missing report is not evidence of clean content.".into(),
                )],
                breadcrumbs: vec!["Audit".into(), "Content audit".into()],
                markdown: None,
            };
        };
        let mut lines = vec![
            line("run", latest.run_id.clone()),
            line("terminal", latest.terminal.clone()),
            line("report state", latest.report_state.clone()),
        ];
        if !latest.detail.is_empty() {
            lines.push(line("detail", latest.detail.clone()));
        }
        for (label, value) in [
            (
                "page family",
                Some(latest.page_family.clone()).filter(|v| !v.is_empty()),
            ),
            (
                "collections",
                (!latest.collections.is_empty()).then(|| latest.collections.join(", ")),
            ),
            ("policy digest", latest.policy_digest.clone()),
            ("scope", latest.scope.clone()),
            ("records", latest.records.map(|n| n.to_string())),
            ("exceptions", latest.exceptions.map(|n| n.to_string())),
            (
                "missing coverage",
                latest.missing_coverage.map(|n| n.to_string()),
            ),
            (
                "malformed records",
                latest.malformed_records.map(|n| n.to_string()),
            ),
            ("delta basis", latest.delta_basis.clone()),
            ("report", latest.report_path.clone()),
            ("stderr", latest.stderr_path.clone()),
            ("evidence", latest.evidence_path.clone()),
        ] {
            if let Some(value) = value {
                lines.push(line(label, value));
            }
        }
        if let Some(error) = &self.control.scan_error {
            lines.push(ReadingLine {
                label: Some("scan".into()),
                text: error.clone(),
                tone: Tone::Warn,
                mono: false,
            });
        }
        ReadingModel {
            title: format!("Content audit {}", latest.run_id),
            lines,
            breadcrumbs: vec!["Audit".into(), "Content audit".into()],
            markdown: None,
        }
    }
}

impl AuditModule {
    pub(super) fn source_control_row(&self) -> RowModel {
        let unavailable = self.source_run_unavailable();
        let running = self
            .running
            .as_ref()
            .filter(|job| job.mode == ContentAuditMode::Generic);
        let (title, detail, chip, tone) = if let Some(job) = running {
            (
                format!("generic source audit {} is running", job.run_id),
                "cancel from the command palette; artifacts are written under .cv/content-audit/"
                    .into(),
                Chip::new("running", Tone::Warn),
                Tone::Warn,
            )
        } else if let Some(why) = unavailable {
            (
                "generic source audit unavailable".into(),
                why,
                Chip::new("unavailable", Tone::Dim),
                Tone::Dim,
            )
        } else {
            (
                "run generic source audit".into(),
                format!(
                    "rule pack ready at {RULE_PACK_PATH}; findings are advisory and never block publish"
                ),
                Chip::new("ready", Tone::Ok),
                Tone::Normal,
            )
        };
        RowModel {
            key: SOURCE_AUDIT_RUN_KEY.into(),
            title,
            detail,
            badge: Some(chip),
            tone,
            rail: (tone != Tone::Normal).then_some(tone),
            path: false,
        }
    }

    pub(super) fn source_report_row(&self) -> RowModel {
        let Some(latest) = &self.control.latest_source else {
            return RowModel {
                key: SOURCE_AUDIT_REPORT_KEY.into(),
                title: "no generic source-audit findings".into(),
                detail:
                    "complete a run; a missing or malformed findings artifact is never a clean pass"
                        .into(),
                badge: Some(Chip::new("empty", Tone::Dim)),
                tone: Tone::Dim,
                rail: None,
                path: false,
            };
        };
        let degraded = latest.report_state != "intact";
        RowModel {
            key: SOURCE_AUDIT_REPORT_KEY.into(),
            title: format!("latest generic · {}", latest.run_id),
            detail: if latest.detail.is_empty() {
                format!("{} · {}", latest.terminal, latest.report_state)
            } else {
                latest.detail.clone()
            },
            badge: Some(Chip::new(
                latest.report_state.clone(),
                if degraded { Tone::Warn } else { Tone::Ok },
            )),
            tone: if degraded { Tone::Warn } else { Tone::Normal },
            rail: degraded.then_some(Tone::Warn),
            path: false,
        }
    }

    pub(super) fn source_worklist_rows(&self) -> Vec<RowModel> {
        let mut out = Vec::new();
        let mut groups = |dimension: &str, groups: &BTreeMap<String, BTreeSet<String>>| {
            for (name, keys) in groups {
                out.push(RowModel {
                    key: format!("{SOURCE_WORKLIST_PREFIX}{dimension}/{name}"),
                    title: format!("{dimension} · {name}"),
                    detail: format!(
                        "{} finding row(s); advisory source-audit evidence, never publish blocking",
                        keys.len()
                    ),
                    badge: Some(Chip::new(format!("{} rows", keys.len()), Tone::Dim)),
                    tone: Tone::Normal,
                    rail: None,
                    path: false,
                });
            }
        };
        groups("rule", &self.source_worklists.by_rule);
        groups("pack", &self.source_worklists.by_pack);
        groups("collection", &self.source_worklists.by_collection);
        groups(
            "logical population",
            &self.source_worklists.by_logical_population,
        );
        groups("participant", &self.source_worklists.by_participant);
        groups("delta class", &self.source_worklists.by_delta_class);
        out
    }

    pub(super) fn source_control_reading(&self) -> ReadingModel {
        let line = |label: &str, text: String| ReadingLine {
            label: Some(label.into()),
            text,
            tone: Tone::Normal,
            mono: false,
        };
        let mut lines = vec![
            line(
                "mode",
                "boris-content-audit --mode=generic (typed adapter; no free-form argv)".into(),
            ),
            line(
                "rule pack",
                format!("{} · {:?}", RULE_PACK_PATH, self.rule_pack_status.state),
            ),
            line(
                "authority",
                "advisory-only Capture Vector enforcement; repository blocking_intent is preserved as data and never blocks publish".into(),
            ),
        ];
        if let Some(job) = self
            .running
            .as_ref()
            .filter(|job| job.mode == ContentAuditMode::Generic)
        {
            lines.push(line("running", job.run_id.clone()));
        }
        ReadingModel {
            title: "Generic source audit".into(),
            lines,
            breadcrumbs: vec!["Audit".into(), "Content audit".into()],
            markdown: None,
        }
    }

    pub(super) fn source_report_reading(&self) -> ReadingModel {
        let line = |label: &str, text: String| ReadingLine {
            label: Some(label.into()),
            text,
            tone: Tone::Normal,
            mono: false,
        };
        let Some(latest) = &self.control.latest_source else {
            return ReadingModel {
                title: "No generic source-audit findings".into(),
                lines: vec![line(
                    "state",
                    "No completed findings.v1.json is known. Missing evidence is not evidence of clean content.".into(),
                )],
                breadcrumbs: vec!["Audit".into(), "Content audit".into()],
                markdown: None,
            };
        };
        let mut lines = vec![
            line("run", latest.run_id.clone()),
            line("terminal", latest.terminal.clone()),
            line("artifact state", latest.report_state.clone()),
        ];
        for (label, value) in [
            (
                "detail",
                (!latest.detail.is_empty()).then(|| latest.detail.clone()),
            ),
            ("findings", latest.findings.map(|n| n.to_string())),
            ("rule-pack digest", latest.rule_pack_digest.clone()),
            ("delta basis", latest.delta_basis.clone()),
            ("findings artifact", latest.report_path.clone()),
            ("baseline artifact", latest.baseline_path.clone()),
            ("stderr", latest.stderr_path.clone()),
            ("evidence", latest.evidence_path.clone()),
        ] {
            if let Some(value) = value {
                lines.push(line(label, value));
            }
        }
        lines.push(line(
            "publish",
            "advisory only — these rows do not block preflight or publish".into(),
        ));
        ReadingModel {
            title: format!("Generic source audit {}", latest.run_id),
            lines,
            breadcrumbs: vec!["Audit".into(), "Content audit".into()],
            markdown: None,
        }
    }

    pub(super) fn source_worklist_reading(&self, key: &str) -> ReadingModel {
        let Some((dimension, name)) = key
            .strip_prefix(SOURCE_WORKLIST_PREFIX)
            .and_then(|rest| rest.split_once('/'))
        else {
            return ReadingModel::default();
        };
        let groups = match dimension {
            "rule" => &self.source_worklists.by_rule,
            "pack" => &self.source_worklists.by_pack,
            "collection" => &self.source_worklists.by_collection,
            "logical population" => &self.source_worklists.by_logical_population,
            "participant" => &self.source_worklists.by_participant,
            "delta class" => &self.source_worklists.by_delta_class,
            _ => return ReadingModel::default(),
        };
        let Some(keys) = groups.get(name) else {
            return ReadingModel::default();
        };
        let mut lines = vec![ReadingLine {
            label: Some("membership".into()),
            text: format!("{} finding row(s) in {dimension} {name}", keys.len()),
            tone: Tone::Normal,
            mono: false,
        }];
        for key in keys.iter().take(12) {
            lines.push(ReadingLine {
                label: Some("row".into()),
                text: key.clone(),
                tone: Tone::Dim,
                mono: true,
            });
        }
        lines.push(ReadingLine {
            label: Some("publish".into()),
            text: "advisory only — this worklist never blocks preflight or publish".into(),
            tone: Tone::Dim,
            mono: false,
        });
        ReadingModel {
            title: format!("{dimension} · {name}"),
            lines,
            breadcrumbs: vec!["Audit".into(), "Content audit".into(), "Worklists".into()],
            markdown: None,
        }
    }
}

impl AuditModule {
    /// The honest next step behind a disabled content-audit run, when one
    /// already exists as a command. Tool discovery belongs in Doctor; an
    /// absent or locally unusable policy belongs in its setup dialog.
    fn run_next_action(&self) -> Option<CommandAction> {
        if self.running.is_some() {
            return Some(CommandAction::new(
                "Cancel content audit",
                CANCEL_CONTENT_AUDIT,
            ));
        }
        if self.tool_ready().is_err() {
            return Some(CommandAction::new("Open Doctor", "shell.doctor"));
        }
        match self.policy_status.state {
            PolicyFileState::Absent | PolicyFileState::Unusable { .. } => Some(CommandAction::new(
                "Set up content-audit policy",
                POLICY_SETUP,
            )),
            PolicyFileState::NoWorkspace | PolicyFileState::Present { .. } => None,
        }
    }
}

impl AuditModule {
    fn source_run_next_action(&self) -> Option<CommandAction> {
        if self.running.is_some() {
            return Some(CommandAction::new(
                "Cancel content audit",
                CANCEL_CONTENT_AUDIT,
            ));
        }
        if self.tool_ready().is_err() {
            return Some(CommandAction::new("Open Doctor", "shell.doctor"));
        }
        match self.rule_pack_status.state {
            PolicyFileState::Absent | PolicyFileState::Unusable { .. } => Some(CommandAction::new(
                "Set up source-audit rule pack",
                SOURCE_AUDIT_SETUP,
            )),
            PolicyFileState::NoWorkspace | PolicyFileState::Present { .. } => None,
        }
    }
}

impl CommandPort for AuditModule {
    fn commands(&self) -> Vec<CommandSpec> {
        let no_selection = || {
            self.selected
                .as_deref()
                .and_then(|key| self.entry(key))
                .is_none()
                .then(|| "select a finding first".to_string())
        };
        let run_why = self.run_unavailable();
        let run_action = run_why.as_ref().and_then(|_| self.run_next_action());
        let report_why = match self
            .control
            .latest
            .as_ref()
            .and_then(|latest| latest.report_path.as_ref())
        {
            Some(_) => None,
            None if self.control.latest.is_some() => {
                Some("the latest content audit produced no complete report.v2.json".into())
            }
            None => Some("complete a content audit first".into()),
        };
        let source_why = self.source_run_unavailable();
        let source_action = source_why
            .as_ref()
            .and_then(|_| self.source_run_next_action());
        let source_open_why = match self
            .control
            .latest_source
            .as_ref()
            .and_then(|latest| latest.report_path.as_ref())
        {
            Some(_) => None,
            None if self.control.latest_source.is_some() => {
                Some("the latest generic source audit produced no complete findings.v1.json".into())
            }
            None => Some("complete a generic source audit first".into()),
        };
        let mut commands = vec![
            CommandSpec::new(POLICY_SETUP, "Set up content-audit policy…"),
            CommandSpec::new(SOURCE_AUDIT_SETUP, "Set up source-audit rule pack…"),
            CommandSpec::new(RUN_CONTENT_AUDIT, "Run content audit")
                .disabled(run_why.clone())
                .disabled_action(run_action.clone()),
            CommandSpec::new(
                RUN_CONTENT_AUDIT_SCOPED,
                "Run content audit with collections…",
            )
            .disabled(run_why)
            .disabled_action(run_action),
            CommandSpec::new(RUN_SOURCE_AUDIT, "Run generic source audit")
                .disabled(source_why)
                .disabled_action(source_action),
            CommandSpec::new(
                OPEN_SOURCE_AUDIT_FINDINGS,
                "Open latest source-audit findings",
            )
            .disabled(source_open_why),
            CommandSpec::new(CANCEL_CONTENT_AUDIT, "Cancel content audit")
                .disabled((self.running.is_none()).then(|| "no content audit is running".into())),
            CommandSpec::new(
                OPEN_CONTENT_AUDIT_REPORT,
                "Open latest content-audit report",
            )
            .disabled(report_why),
            CommandSpec::new("audit.snooze", "Snooze finding (ignore)").disabled(no_selection()),
            CommandSpec::new("audit.wontfix", "Mark finding won't fix").disabled(no_selection()),
            CommandSpec::new("audit.reopen", "Reopen finding").disabled(no_selection()),
        ];
        commands.extend(self.filter_commands());
        commands
    }

    fn run(&mut self, command: &str) -> Vec<Intent> {
        if let Some(intents) = self.run_filter_command(command) {
            return intents;
        }
        match command {
            POLICY_SETUP => self.policy_setup(),
            RUN_CONTENT_AUDIT => self.start_content_audit(Vec::new()),
            SOURCE_AUDIT_SETUP => self.rule_pack_setup(),
            RUN_SOURCE_AUDIT => self.start_source_audit(),
            OPEN_SOURCE_AUDIT_FINDINGS => self.open_latest_source_findings(),
            RUN_CONTENT_AUDIT_SCOPED => self.scoped_dialog(),
            CANCEL_CONTENT_AUDIT => self.cancel_content_audit(),
            OPEN_CONTENT_AUDIT_REPORT => self.open_latest_report(),
            "audit.snooze" => self.transition(FindingLifecycle::Ignored),
            "audit.wontfix" => self.transition(FindingLifecycle::Wontfix),
            "audit.reopen" => self.transition(FindingLifecycle::Open),
            _ => Vec::new(),
        }
    }
}

impl ContentAuditEvidencePort for AuditModule {
    fn merge_content_audit(&mut self, evidence: ContentAuditEvidence) {
        match &evidence {
            ContentAuditEvidence::Complete(run) => {
                self.control.latest = Some(latest_from_complete_run(run));
            }
            ContentAuditEvidence::GenericComplete(run) => {
                self.control.latest_source = Some(latest_from_generic_run(run));
            }
            ContentAuditEvidence::Failed(_) => {}
        }
        self.running = None;
        self.merge_content_audit(evidence);
    }

    fn content_audit_started(&mut self, _requested: &str, job: &ContentAuditJob) {
        self.running = Some(job.clone());
    }

    fn content_audit_finished(
        &mut self,
        job: &ContentAuditJob,
        summary: &cv_core::events::shell::ContentAuditRunSummary,
    ) {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.operation == job.operation)
        {
            self.running = None;
        }
        let latest = latest_from_summary(summary);
        if job.mode == ContentAuditMode::Generic {
            self.control.latest_source = Some(latest);
        } else {
            self.control.latest = Some(latest);
        }
    }
}

fn latest_from_complete_run(run: &ContentAuditCompleteRun) -> LatestContentAudit {
    let report = &run.report;
    LatestContentAudit {
        run_id: run.run_id.clone(),
        lifecycle: "finished".into(),
        report_state: "intact".into(),
        terminal: "completed".into(),
        detail: format!(
            "{} source record(s), {} poetry record(s), {} exception(s)",
            report.totals.source_records,
            report.totals.poetry_records,
            report.exceptions.len()
        ),
        evidence_path: run.evidence_path.as_ref().map(|path| {
            path.strip_suffix("out/report.v2.json")
                .unwrap_or(path)
                .trim_end_matches('/')
                .to_string()
        }),
        report_path: run.evidence_path.clone(),
        stderr_path: None,
        page_family: report.page_family.as_str().into(),
        collections: report.collection_filter.clone(),
        policy_digest: Some(report.policy_digest.clone()),
        scope: Some(format!(
            "{} · {}",
            report.scope.type_name.as_str(),
            report.scope.totals.as_str()
        )),
        records: Some(report.totals.records_discovered),
        exceptions: Some(report.exceptions.len() as u64),
        missing_coverage: Some(report.missing_coverage.len() as u64),
        malformed_records: Some(report.totals.malformed_records),
        delta_basis: run.delta_basis.previous_report_path.clone(),
        rule_pack_digest: None,
        findings: None,
        baseline_path: None,
    }
}

fn latest_from_generic_run(run: &SourceAuditCompleteRun) -> LatestContentAudit {
    LatestContentAudit {
        run_id: run.run_id.clone(),
        lifecycle: "finished".into(),
        report_state: "intact".into(),
        terminal: "completed".into(),
        detail: format!(
            "{} finding(s), {} rule(s), baseline {}",
            run.findings.findings.len(),
            run.findings
                .findings
                .iter()
                .map(|f| &f.rule_id)
                .collect::<BTreeSet<_>>()
                .len(),
            if run.baseline.is_some() {
                "produced"
            } else {
                "not requested"
            }
        ),
        evidence_path: run.evidence_path.as_ref().map(|path| {
            path.strip_suffix("out/findings.v1.json")
                .unwrap_or(path)
                .trim_end_matches('/')
                .to_string()
        }),
        report_path: run.evidence_path.clone(),
        stderr_path: None,
        page_family: "markdown".into(),
        collections: Vec::new(),
        policy_digest: None,
        scope: Some(run.findings.source.content_root.clone()),
        records: Some(run.findings.inputs.audited),
        exceptions: None,
        missing_coverage: None,
        malformed_records: None,
        delta_basis: run.previous_findings_path.clone(),
        rule_pack_digest: Some(run.findings.rule_pack.digest.as_str().into()),
        findings: Some(run.findings.findings.len() as u64),
        baseline_path: run.baseline_path.clone(),
    }
}

fn latest_from_summary(
    summary: &cv_core::events::shell::ContentAuditRunSummary,
) -> LatestContentAudit {
    LatestContentAudit {
        run_id: summary.run_id.clone(),
        lifecycle: "finished".into(),
        report_state: if summary.report_path.is_some() {
            "intact".into()
        } else {
            "not completion evidence".into()
        },
        terminal: format!("{:?}", summary.terminal),
        detail: summary.detail.clone(),
        evidence_path: summary.evidence_path.clone(),
        report_path: summary.report_path.clone(),
        stderr_path: summary.stderr_path.clone(),
        page_family: String::new(),
        collections: Vec::new(),
        policy_digest: None,
        scope: None,
        records: None,
        exceptions: None,
        missing_coverage: None,
        malformed_records: None,
        delta_basis: None,
        rule_pack_digest: None,
        findings: None,
        baseline_path: None,
    }
}
