//! Audit port: artifact bytes from the built HTML tree, lifecycle
//! transitions into `.cv/audit/lifecycle.jsonl` (`cv_store::audit`).

use cv_core::id::StableId;
use cv_core::rules::{DedupKey, FindingLifecycle};
use cv_core::store::{SmartFilter, SmartFilterLoad};
use cv_model::modules::audit::AuditPort;
use cv_store::audit::{DIR, FILTERS, FilterLog, LIFECYCLE, LifecycleLog};
use std::io::Read;
use std::path::{Component, Path};

/// Rendered artifacts larger than this are reported unreadable.
const MAX_ARTIFACT_BYTES: u64 = 32 << 20;

pub struct DiskPort {
    log: Option<LifecycleLog>,
    filters: Option<FilterLog>,
    loaded: Vec<(DedupKey, FindingLifecycle)>,
    loaded_filters: Vec<SmartFilter>,
    filter_warning: Option<String>,
}

impl DiskPort {
    /// No workspace: transitions live for the session only.
    pub fn ephemeral() -> Self {
        Self::ephemeral_with_filters(Vec::new(), None)
    }

    pub fn ephemeral_with_filters(filters: Vec<SmartFilter>, warning: Option<String>) -> Self {
        Self {
            log: None,
            filters: None,
            loaded: Vec::new(),
            loaded_filters: filters,
            filter_warning: warning,
        }
    }

    pub fn open(root: &Path) -> Result<Self, cv_store::audit::Error> {
        let (log, loaded, _) = LifecycleLog::open(root)?;
        let (filters, loaded_filters, scan) = FilterLog::open(root)?;
        Ok(Self {
            log: Some(log),
            filters: Some(filters),
            loaded,
            loaded_filters,
            filter_warning: scan_warning(scan),
        })
    }
}

fn scan_warning(scan: cv_store::audit::Scan) -> Option<String> {
    let mut parts = Vec::new();
    if scan.undecodable > 0 {
        parts.push(format!("{} undecodable line(s) skipped", scan.undecodable));
    }
    if scan.unsupported > 0 {
        parts.push(format!(
            "{} unsupported-schema line(s) skipped",
            scan.unsupported
        ));
    }
    if scan.torn_bytes > 0 {
        parts.push(format!("{} torn byte(s) truncated", scan.torn_bytes));
    }
    (!parts.is_empty()).then(|| format!("corruption recovered: {}", parts.join(", ")))
}

impl AuditPort for DiskPort {
    fn read(&self, root: &str, rel: &str) -> Result<Vec<u8>, String> {
        let p = Path::new(rel);
        if !p.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(format!("{rel}: path escapes the artifact root"));
        }
        let root = Path::new(root)
            .canonicalize()
            .map_err(|e| format!("{rel}: {e}"))?;
        let path = root
            .join(p)
            .canonicalize()
            .map_err(|e| format!("{rel}: {e}"))?;
        if !path.starts_with(&root) {
            return Err(format!("{rel}: path escapes the artifact root"));
        }
        let meta = std::fs::metadata(&path).map_err(|e| format!("{rel}: {e}"))?;
        if !meta.is_file() {
            return Err(format!("{rel}: artifact is not a regular file"));
        }
        if meta.len() > MAX_ARTIFACT_BYTES {
            return Err(format!(
                "{rel}: {} bytes exceeds the audit limit",
                meta.len()
            ));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(MAX_ARTIFACT_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|e| format!("{rel}: {e}"))?;
        if bytes.len() as u64 > MAX_ARTIFACT_BYTES {
            return Err(format!("{rel}: artifact exceeds the audit limit"));
        }
        Ok(bytes)
    }

    fn lifecycle(&mut self) -> Result<Vec<(DedupKey, FindingLifecycle)>, String> {
        Ok(std::mem::take(&mut self.loaded))
    }

    fn record(&mut self, key: &DedupKey, to: FindingLifecycle) -> Result<(), String> {
        match &mut self.log {
            Some(l) => l.append(key, to).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    fn filters(&mut self) -> Result<SmartFilterLoad, String> {
        Ok(SmartFilterLoad {
            filters: std::mem::take(&mut self.loaded_filters),
            warning: self.filter_warning.take(),
        })
    }

    fn save_filter(&mut self, filter: &SmartFilter) -> Result<(), String> {
        match &mut self.filters {
            Some(l) => l.save(filter).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    fn delete_filter(&mut self, id: &StableId) -> Result<(), String> {
        match &mut self.filters {
            Some(l) => l.delete(id).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    fn describe(&self) -> String {
        match self.log {
            Some(_) => format!("{DIR}/{LIFECYCLE} + {FILTERS}"),
            None => "session only (no workspace)".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_reads_enforce_the_limit_and_reject_directories() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("page.html");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_ARTIFACT_BYTES + 1).unwrap();
        let port = DiskPort::ephemeral();
        assert!(
            port.read(root.path().to_str().unwrap(), "page.html")
                .is_err()
        );
        file.set_len(MAX_ARTIFACT_BYTES).unwrap();
        assert_eq!(
            port.read(root.path().to_str().unwrap(), "page.html")
                .unwrap()
                .len() as u64,
            MAX_ARTIFACT_BYTES
        );
        std::fs::create_dir(root.path().join("dir")).unwrap();
        assert!(port.read(root.path().to_str().unwrap(), "dir").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn artifact_symlinks_cannot_escape_the_build_root() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("page.html");
        std::fs::write(&victim, "outside").unwrap();
        std::os::unix::fs::symlink(&victim, root.path().join("page.html")).unwrap();
        let port = DiskPort::ephemeral();
        assert!(
            port.read(root.path().to_str().unwrap(), "page.html")
                .is_err()
        );
    }
}
