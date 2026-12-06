//! Disk boundary for the workspace-local content-audit editorial policy.

use cv_core::engine::WriteOutcome;
use cv_model::modules::audit::{
    ContentAuditControl, ContentAuditPolicyPort, EMPTY_STARTER_POLICY, EMPTY_STARTER_RULE_PACK,
    LatestContentAudit, POLICY_PATH, PolicyFileState, PolicyStatus, RULE_PACK_PATH, RulePackStatus,
};
use cv_store::paths::{confined, is_link};
use std::path::{Path, PathBuf};

const MAX_POLICY_BYTES: u64 = 1024 * 1024;

pub fn control_from_doctor_state(
    root: &Path,
    state: &cv_model::modules::doctor::ContentAuditState,
) -> ContentAuditControl {
    use cv_model::modules::doctor::ContentAuditState as S;
    let tool = match state {
        S::NoWorkspace => cv_model::modules::audit::ContentAuditToolState::NoWorkspace,
        S::Located { source, .. } => cv_model::modules::audit::ContentAuditToolState::Ready {
            source: source.clone(),
        },
        S::Absent { searched } => cv_model::modules::audit::ContentAuditToolState::Absent {
            reason: format!(
                "boris-content-audit was not found ({} location(s) searched); build it with scripts/fetch-content-audit.sh or set CV_CONTENT_AUDIT_BIN",
                searched.len()
            ),
        },
        S::OverrideMissing { path } => cv_model::modules::audit::ContentAuditToolState::Absent {
            reason: format!("CV_CONTENT_AUDIT_BIN is not an executable: {path}"),
        },
        S::Mismatch { found, want, .. } => {
            cv_model::modules::audit::ContentAuditToolState::Mismatch {
                found: found.clone(),
                want: want.clone(),
            }
        }
        S::Failed { error } => cv_model::modules::audit::ContentAuditToolState::Failed {
            reason: format!("boris-content-audit gate failed: {error}"),
        },
    };
    let mut control = ContentAuditControl {
        tool,
        latest: None,
        latest_source: None,
        scan_error: None,
    };
    match cv_store::content_audit::inspect(root) {
        Ok(mut runs) => {
            runs.sort_by(|a, b| {
                let time = |item: &cv_store::content_audit::RunInspection| {
                    item.run.record.as_ref().map(|r| r.started_ms).unwrap_or(0)
                };
                time(b).cmp(&time(a)).then(a.run.id.cmp(&b.run.id))
            });
            control.latest = runs
                .iter()
                .filter(|item| {
                    item.run
                        .record
                        .as_ref()
                        .is_ok_and(|rec| rec.mode == "poetry")
                })
                .find_map(|item| {
                    let rec = item.run.record.as_ref().ok()?;
                    let lifecycle = format!("{:?}", item.lifecycle).to_lowercase();
                    let report_state = format!("{:?}", item.report.state).to_lowercase();
                    let report_path = (item.report.state
                        == cv_store::content_audit::ReportState::Intact
                        && matches!(rec.report_format.as_str(), "json" | "all"))
                    .then(|| format!(".cv/content-audit/{}/out/report.v2.json", rec.run_id));
                    let mut latest = LatestContentAudit {
                        run_id: rec.run_id.clone(),
                        lifecycle,
                        report_state,
                        terminal: rec
                            .finished
                            .as_ref()
                            .map(|f| format!("{:?}", f.exit))
                            .unwrap_or_else(|| {
                                if rec.refused.is_some() {
                                    "Refused".into()
                                } else {
                                    "Running".into()
                                }
                            }),
                        detail: rec.refused.clone().unwrap_or_else(|| {
                            rec.finished
                                .as_ref()
                                .map(|f| f.outcome.clone())
                                .unwrap_or_default()
                        }),
                        evidence_path: Some(format!(".cv/content-audit/{}", rec.run_id)),
                        report_path,
                        stderr_path: rec
                            .stderr_bytes
                            .map(|_| format!(".cv/content-audit/{}/stderr.log", rec.run_id)),
                        page_family: rec.page_family.clone(),
                        collections: rec.collections.clone(),
                        policy_digest: rec.policy.as_ref().map(|p| p.digest.clone()),
                        scope: None,
                        records: None,
                        exceptions: None,
                        missing_coverage: None,
                        malformed_records: None,
                        delta_basis: rec.previous_report.as_ref().map(|p| p.path.clone()),
                        rule_pack_digest: rec.rule_pack.as_ref().map(|p| p.digest.clone()),
                        findings: None,
                        baseline_path: None,
                    };
                    if let Some(path) = &latest.report_path
                        && let Ok(bytes) = std::fs::read(root.join(path))
                        && let Ok(report) = cv_contracts::content_audit::ReportV2::decode(&bytes)
                    {
                        latest.scope = Some(format!(
                            "{} · {}",
                            report.scope.type_name.as_str(),
                            report.scope.totals.as_str()
                        ));
                        latest.records = Some(report.totals.records_discovered);
                        latest.exceptions = Some(report.exceptions.len() as u64);
                        latest.missing_coverage = Some(report.missing_coverage.len() as u64);
                        latest.malformed_records = Some(report.totals.malformed_records);
                        latest.detail = format!(
                            "{} source record(s), {} poetry record(s), {} exception(s)",
                            report.totals.source_records,
                            report.totals.poetry_records,
                            report.exceptions.len()
                        );
                    }
                    Some(latest)
                });
            control.latest_source = runs
                .iter()
                .filter(|item| {
                    item.run
                        .record
                        .as_ref()
                        .is_ok_and(|rec| rec.mode == "generic")
                })
                .find_map(|item| {
                    let rec = item.run.record.as_ref().ok()?;
                    let intact = item.report.state == cv_store::content_audit::ReportState::Intact;
                    let findings_path = intact
                        .then(|| format!(".cv/content-audit/{}/out/findings.v1.json", rec.run_id));
                    let mut latest = LatestContentAudit {
                        run_id: rec.run_id.clone(),
                        lifecycle: format!("{:?}", item.lifecycle).to_lowercase(),
                        report_state: format!("{:?}", item.report.state).to_lowercase(),
                        terminal: rec
                            .finished
                            .as_ref()
                            .map(|f| format!("{:?}", f.exit))
                            .unwrap_or_else(|| {
                                if rec.refused.is_some() {
                                    "Refused".into()
                                } else {
                                    "Running".into()
                                }
                            }),
                        detail: rec.refused.clone().unwrap_or_else(|| {
                            rec.finished
                                .as_ref()
                                .map(|f| f.outcome.clone())
                                .unwrap_or_default()
                        }),
                        evidence_path: Some(format!(".cv/content-audit/{}", rec.run_id)),
                        report_path: findings_path.clone(),
                        stderr_path: rec
                            .stderr_bytes
                            .map(|_| format!(".cv/content-audit/{}/stderr.log", rec.run_id)),
                        page_family: rec.page_family.clone(),
                        collections: Vec::new(),
                        policy_digest: None,
                        scope: Some(rec.source.content_root.clone()),
                        records: None,
                        exceptions: None,
                        missing_coverage: None,
                        malformed_records: None,
                        delta_basis: rec.previous_findings.as_ref().map(|p| p.path.clone()),
                        rule_pack_digest: rec.rule_pack.as_ref().map(|p| p.digest.clone()),
                        findings: None,
                        baseline_path: rec.previous_findings.as_ref().map(|_| {
                            format!(".cv/content-audit/{}/out/baseline.v1.json", rec.run_id)
                        }),
                    };
                    if let Some(path) = &findings_path
                        && let Ok(bytes) = std::fs::read(root.join(path))
                        && let Ok(findings) = cv_contracts::source_audit::FindingsV1::decode(&bytes)
                    {
                        latest.findings = Some(findings.findings.len() as u64);
                        latest.records = Some(findings.inputs.audited);
                        latest.detail = format!(
                            "{} finding(s), {} source(s) audited",
                            findings.findings.len(),
                            findings.inputs.audited
                        );
                    }
                    Some(latest)
                });
        }
        Err(e) => control.scan_error = Some(format!("content-audit evidence scan failed: {e}")),
    }
    control
}

pub struct DiskPort {
    root: Option<PathBuf>,
    control: ContentAuditControl,
}

impl DiskPort {
    pub fn ephemeral() -> Self {
        Self {
            root: None,
            control: ContentAuditControl::default(),
        }
    }

    pub fn workspace(root: PathBuf) -> Self {
        Self {
            root: Some(root),
            control: ContentAuditControl::default(),
        }
    }

    fn status_for(root: &Path) -> Result<PolicyStatus, String> {
        let rel = Path::new(POLICY_PATH);
        let path = match confined(root, rel) {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
                return Ok(PolicyStatus::new(PolicyFileState::Unusable {
                    reason: "workspace-confined resolution refused .cv or the policy path".into(),
                }));
            }
            Err(e) => return Err(format!("cannot resolve {POLICY_PATH}: {e}")),
        };
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PolicyStatus::new(PolicyFileState::Absent));
            }
            Err(e) => {
                return Ok(PolicyStatus::new(PolicyFileState::Unusable {
                    reason: format!("cannot inspect the policy path: {e}"),
                }));
            }
        };
        if is_link(&meta) {
            return Ok(PolicyStatus::new(PolicyFileState::Unusable {
                reason: "the policy path is a symlink or reparse point".into(),
            }));
        }
        if !meta.is_file() {
            return Ok(PolicyStatus::new(PolicyFileState::Unusable {
                reason: "the policy path is not a regular file".into(),
            }));
        }
        match std::fs::File::open(&path) {
            Ok(_) => Ok(PolicyStatus::new(PolicyFileState::Present {
                bytes: meta.len(),
            })),
            Err(e) => Ok(PolicyStatus::new(PolicyFileState::Unusable {
                reason: format!("the policy file is not readable: {e}"),
            })),
        }
    }

    fn rule_pack_status_for(root: &Path) -> Result<RulePackStatus, String> {
        let rel = Path::new(RULE_PACK_PATH);
        let path = match confined(root, rel) {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
                return Ok(RulePackStatus::new(PolicyFileState::Unusable {
                    reason: "workspace-confined resolution refused .cv or the rule-pack path"
                        .into(),
                }));
            }
            Err(e) => return Err(format!("cannot resolve {RULE_PACK_PATH}: {e}")),
        };
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(RulePackStatus::new(PolicyFileState::Absent));
            }
            Err(e) => {
                return Ok(RulePackStatus::new(PolicyFileState::Unusable {
                    reason: format!("cannot inspect the rule-pack path: {e}"),
                }));
            }
        };
        if is_link(&meta) {
            return Ok(RulePackStatus::new(PolicyFileState::Unusable {
                reason: "the rule-pack path is a symlink or reparse point".into(),
            }));
        }
        if !meta.is_file() {
            return Ok(RulePackStatus::new(PolicyFileState::Unusable {
                reason: "the rule-pack path is not a regular file".into(),
            }));
        }
        if meta.len() > MAX_POLICY_BYTES {
            return Ok(RulePackStatus::new(PolicyFileState::Unusable {
                reason: format!(
                    "the rule pack is {} bytes, above Capture Vector's {MAX_POLICY_BYTES}-byte transport bound",
                    meta.len()
                ),
            }));
        }
        match std::fs::File::open(&path) {
            Ok(_) => Ok(RulePackStatus::new(PolicyFileState::Present {
                bytes: meta.len(),
            })),
            Err(e) => Ok(RulePackStatus::new(PolicyFileState::Unusable {
                reason: format!("the rule-pack file is not readable: {e}"),
            })),
        }
    }

    fn write_new_rule_pack(&mut self, bytes: &[u8]) -> Result<RulePackStatus, String> {
        let Some(root) = self.root.clone() else {
            return Err("no workspace is open; the rule pack was not created".into());
        };
        match cv_engine::write::write_staged(&root, RULE_PACK_PATH, bytes, None) {
            Ok(WriteOutcome::Written { .. }) => Self::rule_pack_status_for(&root),
            Ok(WriteOutcome::StaleBase { .. }) => Err(format!(
                "{RULE_PACK_PATH} already exists; creation and import are no-clobber"
            )),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write_new(&mut self, bytes: &[u8]) -> Result<PolicyStatus, String> {
        let Some(root) = self.root.clone() else {
            return Err("no workspace is open; the policy was not created".into());
        };
        match cv_engine::write::write_staged(&root, POLICY_PATH, bytes, None) {
            Ok(WriteOutcome::Written { .. }) => Self::status_for(&root),
            Ok(WriteOutcome::StaleBase { .. }) => Err(format!(
                "{POLICY_PATH} already exists; creation and import are no-clobber"
            )),
            Err(e) => Err(e.to_string()),
        }
    }
}

impl DiskPort {
    pub fn workspace_with_control(root: PathBuf, control: ContentAuditControl) -> Self {
        Self {
            root: Some(root),
            control,
        }
    }
}

impl ContentAuditPolicyPort for DiskPort {
    fn status(&mut self) -> Result<PolicyStatus, String> {
        let Some(root) = &self.root else {
            return Ok(PolicyStatus::new(PolicyFileState::NoWorkspace));
        };
        Self::status_for(root)
    }

    fn create_starter(&mut self) -> Result<PolicyStatus, String> {
        self.write_new(EMPTY_STARTER_POLICY.as_bytes())
    }

    fn rule_pack_status(&mut self) -> Result<RulePackStatus, String> {
        let Some(root) = &self.root else {
            return Ok(RulePackStatus::new(PolicyFileState::NoWorkspace));
        };
        Self::rule_pack_status_for(root)
    }

    fn create_rule_pack_starter(&mut self) -> Result<RulePackStatus, String> {
        self.write_new_rule_pack(EMPTY_STARTER_RULE_PACK.as_bytes())
    }

    fn import_rule_pack(&mut self, source: &Path) -> Result<RulePackStatus, String> {
        let meta = std::fs::metadata(source).map_err(|e| {
            format!(
                "selected rule pack {} is not readable: {e}",
                source.display()
            )
        })?;
        if !meta.is_file() {
            return Err(format!(
                "selected rule pack {} is not a regular file",
                source.display()
            ));
        }
        if meta.len() > MAX_POLICY_BYTES {
            return Err(format!(
                "selected rule pack is {} bytes, above Capture Vector's {}-byte import bound",
                meta.len(),
                MAX_POLICY_BYTES
            ));
        }
        let bytes = std::fs::read(source).map_err(|e| {
            format!(
                "selected rule pack {} is not readable: {e}",
                source.display()
            )
        })?;
        self.write_new_rule_pack(&bytes)
    }

    fn control(&mut self) -> ContentAuditControl {
        self.control.clone()
    }

    fn import(&mut self, source: &Path) -> Result<PolicyStatus, String> {
        let meta = std::fs::metadata(source)
            .map_err(|e| format!("selected policy {} is not readable: {e}", source.display()))?;
        if !meta.is_file() {
            return Err(format!(
                "selected policy {} is not a regular file",
                source.display()
            ));
        }
        if meta.len() > MAX_POLICY_BYTES {
            return Err(format!(
                "selected policy is {} bytes, above Capture Vector's {}-byte import bound",
                meta.len(),
                MAX_POLICY_BYTES
            ));
        }
        let bytes = std::fs::read(source)
            .map_err(|e| format!("selected policy {} is not readable: {e}", source.display()))?;
        self.write_new(&bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("workspace");
        std::fs::create_dir_all(&root).unwrap();
        (t, root)
    }

    #[test]
    fn starter_creation_is_exact_explicit_and_no_clobber() {
        let (_t, root) = workspace();
        let mut port = DiskPort::workspace(root.clone());
        let status = port.create_starter().unwrap();
        assert!(matches!(status.state, PolicyFileState::Present { .. }));
        assert_eq!(
            std::fs::read_to_string(root.join(POLICY_PATH)).unwrap(),
            EMPTY_STARTER_POLICY
        );
        assert!(port.create_starter().is_err());
        assert_eq!(
            std::fs::read_to_string(root.join(POLICY_PATH)).unwrap(),
            EMPTY_STARTER_POLICY
        );
    }

    #[test]
    fn import_copies_bytes_without_overwriting_the_policy() {
        let (_t, root) = workspace();
        let source = root.join("source-policy.json");
        std::fs::write(&source, b"{\"schema_version\":1}\n").unwrap();
        let mut port = DiskPort::workspace(root.clone());
        port.import(&source).unwrap();
        assert_eq!(
            std::fs::read(root.join(POLICY_PATH)).unwrap(),
            b"{\"schema_version\":1}\n"
        );
        std::fs::write(&source, b"replacement").unwrap();
        assert!(port.import(&source).is_err());
        assert_eq!(
            std::fs::read(root.join(POLICY_PATH)).unwrap(),
            b"{\"schema_version\":1}\n"
        );
    }

    #[test]
    fn absent_and_non_regular_policy_states_are_distinct() {
        let (_t, root) = workspace();
        let mut port = DiskPort::workspace(root.clone());
        assert_eq!(
            port.status().unwrap().state,
            PolicyFileState::Absent,
            "missing path must not look malformed"
        );
        std::fs::create_dir_all(root.join(POLICY_PATH)).unwrap();
        assert!(
            matches!(
                port.status().unwrap().state,
                PolicyFileState::Unusable { ref reason } if reason.contains("not a regular file")
            ),
            "{:?}",
            port.status().unwrap().state
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_policy_is_a_local_refusal_not_policy_evidence() {
        let (_t, root) = workspace();
        std::fs::create_dir_all(root.join(".cv")).unwrap();
        let target = root.join("target.json");
        std::fs::write(&target, "{}").unwrap();
        std::os::unix::fs::symlink(&target, root.join(POLICY_PATH)).unwrap();
        let mut port = DiskPort::workspace(root);
        assert!(
            matches!(
                port.status().unwrap().state,
                PolicyFileState::Unusable { ref reason } if reason.contains("refused")
            ),
            "{:?}",
            port.status().unwrap().state
        );
    }

    #[test]
    fn no_workspace_never_creates_a_policy() {
        let mut port = DiskPort::ephemeral();
        assert_eq!(port.status().unwrap().state, PolicyFileState::NoWorkspace);
        assert!(port.create_starter().is_err());
    }

    #[test]
    fn rule_pack_creation_and_import_are_byte_preserving_transport_only() {
        let (_t, root) = workspace();
        let mut port = DiskPort::workspace(root.clone());
        let status = port.create_rule_pack_starter().unwrap();
        assert!(matches!(status.state, PolicyFileState::Present { .. }));
        assert_eq!(
            std::fs::read(root.join(RULE_PACK_PATH)).unwrap(),
            EMPTY_STARTER_RULE_PACK.as_bytes()
        );
        assert!(port.create_rule_pack_starter().is_err());

        let (_t2, root2) = workspace();
        let source = root2.join("opaque-rule-pack.binjson");
        let bytes = b"not json\x00\xff transport bytes\n";
        std::fs::write(&source, bytes).unwrap();
        let mut port = DiskPort::workspace(root2.clone());
        port.import_rule_pack(&source).unwrap();
        assert_eq!(std::fs::read(root2.join(RULE_PACK_PATH)).unwrap(), bytes);
        std::fs::write(&source, b"replacement").unwrap();
        assert!(port.import_rule_pack(&source).is_err());
        assert_eq!(std::fs::read(root2.join(RULE_PACK_PATH)).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_rule_pack_is_a_transport_refusal() {
        let (_t, root) = workspace();
        std::fs::create_dir_all(root.join(".cv")).unwrap();
        let target = root.join("target.json");
        std::fs::write(&target, b"{}").unwrap();
        std::os::unix::fs::symlink(&target, root.join(RULE_PACK_PATH)).unwrap();
        let mut port = DiskPort::workspace(root);
        assert!(
            matches!(
                port.rule_pack_status().unwrap().state,
                PolicyFileState::Unusable { ref reason } if reason.contains("refused")
            ),
            "{:?}",
            port.rule_pack_status().unwrap().state
        );
    }
}
