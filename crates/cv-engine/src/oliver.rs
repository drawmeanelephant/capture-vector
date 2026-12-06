//! Pinned Oliver CLI discovery and rendering. Like Boris, Oliver remains an
//! external process; this module is the only production adapter, so Capture
//! Vector never parses Textile/Cooklang/Markdown semantics itself.

use crate::error::EngineError;
use crate::exit::ExitOutcome;
use crate::locate::{self, Locator};
use crate::proc::{CancelToken, boris_command, run_captured};
use cv_core::engine::EngineSource;
use std::path::{Path, PathBuf};

pub const ENV_OVERRIDE: &str = "CV_OLIVER_BIN";
/// Opt-in for a trusted sibling checkout beside the workspace.
pub const ENV_SIBLING: &str = "CV_OLIVER_SIBLING";
pub const OLIVER_VERSION: &str = "oliver 1.3.0";
pub const OLIVER_VCS_REVISION: &str = "967bfdf428ff58b9b6e292d2f0d05184e929fb92";
pub const OLIVER_TAG: &str = "v1.3.0";

pub fn exe_name() -> String {
    format!("oliver{}", std::env::consts::EXE_SUFFIX)
}

/// Every Oliver path the locator probes, in order, with the source it
/// represents. Exposed for diagnostics; locating still happens only here.
pub fn candidates(locator: &Locator) -> Vec<(EngineSource, PathBuf)> {
    locator.candidates_named(&exe_name())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OliverIdentity {
    pub source: EngineSource,
    pub path: PathBuf,
    pub version_line: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OliverError {
    NotFound {
        searched: usize,
    },
    OverrideMissing(PathBuf),
    VersionMismatch {
        path: PathBuf,
        found: String,
        expected: String,
    },
    VersionInvalid {
        path: PathBuf,
        raw: String,
    },
    Spawn(String),
    Render {
        stderr: String,
    },
    OutputInvalid,
    Io(String),
}

impl std::fmt::Display for OliverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { searched } => {
                write!(f, "oliver not found (searched {searched} locations)")
            }
            Self::OverrideMissing(p) => write!(
                f,
                "CV_OLIVER_BIN points at {p:?}, which is not an executable file"
            ),
            Self::VersionMismatch {
                path,
                found,
                expected,
            } => write!(
                f,
                "oliver version mismatch at {path:?}: found {found:?}, pinned {expected:?}"
            ),
            Self::VersionInvalid { path, raw } => write!(
                f,
                "oliver --version at {path:?} is not the pinned CLI identity: {raw:?}"
            ),
            Self::Spawn(e) | Self::Io(e) => write!(f, "oliver process failed: {e}"),
            Self::Render { stderr } if stderr.is_empty() => {
                write!(f, "oliver render failed without stderr")
            }
            Self::Render { stderr } => write!(f, "oliver render failed: {stderr}"),
            Self::OutputInvalid => write!(f, "oliver render stdout was not valid UTF-8"),
        }
    }
}

impl std::error::Error for OliverError {}

/// The production locator: explicit override, bundled beside the app, PATH,
/// then an explicitly trusted sibling checkout. Every candidate is version
/// gated; a mismatch never falls through to a different Oliver.
pub fn locator(root: &Path) -> Locator {
    Locator::from_env_vars(
        ENV_OVERRIDE,
        locate::sibling_checkout_dirs(root, "oliver", locate::env_opt_in(ENV_SIBLING)),
    )
}

fn find(loc: &Locator) -> Result<(EngineSource, PathBuf), OliverError> {
    loc.find_named(&exe_name()).map_err(|e| match e {
        EngineError::NotFound { searched } => OliverError::NotFound {
            searched: searched.len(),
        },
        EngineError::OverrideMissing(p) => OliverError::OverrideMissing(p),
        other => OliverError::Io(other.to_string()),
    })
}

fn expected_line() -> String {
    format!("{OLIVER_VERSION} (commit {OLIVER_VCS_REVISION})")
}

/// Locate and gate the one Oliver build Capture Vector trusts.
pub fn locate_with(loc: &Locator, cwd: &Path) -> Result<Oliver, OliverError> {
    let (source, path) = find(loc)?;
    let never = CancelToken::new();
    let mut cmd = boris_command(&path, cwd);
    cmd.arg("--version");
    let out = run_captured(cmd, None, &never).map_err(|e| OliverError::Spawn(e.to_string()))?;
    if !matches!(out.outcome, ExitOutcome::Exited { code: 0 }) {
        return Err(OliverError::Spawn(format!(
            "--version ended abnormally: {:?}",
            out.outcome
        )));
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let line = raw.lines().next().unwrap_or_default().trim().to_string();
    if line != expected_line() {
        if line.starts_with(OLIVER_VERSION) {
            return Err(OliverError::VersionMismatch {
                path,
                found: line,
                expected: expected_line(),
            });
        }
        return Err(OliverError::VersionInvalid { path, raw });
    }
    Ok(Oliver {
        identity: OliverIdentity {
            source,
            path,
            version_line: line,
        },
        cwd: cwd.to_path_buf(),
    })
}

pub fn locate(root: &Path, override_locator: Option<&Locator>) -> Result<Oliver, OliverError> {
    let production;
    let loc = match override_locator {
        Some(l) => l,
        None => {
            production = locator(root);
            &production
        }
    };
    locate_with(loc, root)
}

/// A located, pinned Oliver CLI. Rendering is one short-lived stdin/stdout
/// process per cold cache entry; semantic correctness belongs to Oliver.
#[derive(Debug, Clone)]
pub struct Oliver {
    identity: OliverIdentity,
    cwd: PathBuf,
}

impl Oliver {
    pub fn identity(&self) -> &OliverIdentity {
        &self.identity
    }

    pub fn render(&self, from: &str, source: &str) -> Result<String, OliverError> {
        let never = CancelToken::new();
        let mut cmd = boris_command(&self.identity.path, &self.cwd);
        cmd.args(["render", "--from", from]);
        let out = run_captured(cmd, Some(source.as_bytes()), &never)
            .map_err(|e| OliverError::Spawn(e.to_string()))?;
        if !matches!(out.outcome, ExitOutcome::Exited { code: 0 }) {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(OliverError::Render { stderr });
        }
        String::from_utf8(out.stdout).map_err(|_| OliverError::OutputInvalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn install(bin: &Path, script: &str) {
        crate::test_support::install_executable(bin, script);
    }

    #[cfg(unix)]
    #[test]
    fn pinned_oliver_renders_stdin_to_stdout() {
        let t = tempfile::tempdir().unwrap();
        let bin = t.path().join("oliver");
        install(
            &bin,
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'oliver 1.3.0 (commit 967bfdf428ff58b9b6e292d2f0d05184e929fb92)'; exit 0; fi\nif [ \"$1 $2 $3\" = 'render --from markdown' ]; then printf '<p>'; cat; printf '</p>\\n'; exit 0; fi\nexit 1\n",
        );
        let loc = Locator {
            env_override: Some(bin),
            ..Locator::default()
        };
        let o = locate_with(&loc, t.path()).unwrap();
        assert_eq!(o.render("markdown", "hello").unwrap(), "<p>hello</p>\n");
    }

    #[cfg(unix)]
    #[test]
    fn mismatched_oliver_is_a_typed_error() {
        let t = tempfile::tempdir().unwrap();
        let bin = t.path().join("oliver");
        install(&bin, "#!/bin/sh\nprintf 'oliver 1.2.0\\n'\n");
        let loc = Locator {
            env_override: Some(bin.clone()),
            ..Locator::default()
        };
        let err = locate_with(&loc, t.path()).unwrap_err();
        assert!(matches!(err, OliverError::VersionInvalid { .. }), "{err:?}");
        assert!(err.to_string().contains("oliver --version"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn render_failure_carries_stderr_honestly() {
        let t = tempfile::tempdir().unwrap();
        let bin = t.path().join("oliver");
        install(
            &bin,
            "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'oliver 1.3.0 (commit 967bfdf428ff58b9b6e292d2f0d05184e929fb92)'; exit 0; fi\nprintf 'parse exploded\\n' >&2; exit 1\n",
        );
        let loc = Locator {
            env_override: Some(bin),
            ..Locator::default()
        };
        let o = locate_with(&loc, t.path()).unwrap();
        let err = o.render("textile", "bad").unwrap_err();
        assert_eq!(
            err,
            OliverError::Render {
                stderr: "parse exploded".into()
            }
        );
    }
}
