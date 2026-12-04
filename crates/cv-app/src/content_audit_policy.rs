//! Disk boundary for the workspace-local content-audit editorial policy.

use cv_core::engine::WriteOutcome;
use cv_model::modules::audit::{
    ContentAuditPolicyPort, EMPTY_STARTER_POLICY, POLICY_PATH, PolicyFileState, PolicyStatus,
};
use cv_store::paths::{confined, is_link};
use std::path::{Path, PathBuf};

const MAX_POLICY_BYTES: u64 = 1024 * 1024;

pub struct DiskPort {
    root: Option<PathBuf>,
}

impl DiskPort {
    pub fn ephemeral() -> Self {
        Self { root: None }
    }

    pub fn workspace(root: PathBuf) -> Self {
        Self { root: Some(root) }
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
}
