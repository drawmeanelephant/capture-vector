//! Canonical filesystem paths in the form the app exposes. Windows
//! `canonicalize` returns `\\?\C:\…` verbatim paths; those are correct for
//! the syscalls that need them but hostile in the UI, recent list, and
//! child-process working directories.

use std::path::{Component, Path, PathBuf};

use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::UnicodeNormalization;

/// Unicode/canonical comparison form for one path component. NFC first
/// catches composed/decomposed aliases; full case folding then catches
/// aliases ordinary lowercase misses (`ß`/`SS`, sigma forms, ligatures);
/// the final NFC pass keeps the folded form canonical.
pub(crate) fn normalize_component(raw: &str) -> String {
    let folded: String = raw.nfc().case_fold().collect();
    folded.nfc().collect()
}

/// Collapse `.` and `..` arithmetically without touching the filesystem.
/// Parent segments cancel the preceding lexical name. At an absolute root
/// they clamp there; in a relative path leading parents remain visible as
/// `..` evidence rather than being silently dropped. This is deliberately
/// lexical containment arithmetic, not symlink semantics: symlinked
/// prefixes are resolved separately before missing suffixes are attached.
pub(crate) fn collapse_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.is_absolute() {
                    out.push("..");
                }
            }
        }
    }
    out
}

/// Normalized comparison components. The root separator is common to all
/// absolute paths on one host; Windows prefixes (drive/share) are retained
/// because they distinguish roots. Parent components remain visible as
/// escape evidence instead of disappearing from the comparison.
pub(crate) fn normalized_parts(path: &Path) -> Vec<String> {
    collapse_lexically(path)
        .components()
        .filter_map(|c| match c {
            Component::Prefix(p) => Some(normalize_component(&p.as_os_str().to_string_lossy())),
            Component::Normal(n) => Some(normalize_component(&n.to_string_lossy())),
            Component::ParentDir => Some("..".into()),
            _ => None,
        })
        .collect()
}

fn component_os(component: Option<Component<'_>>) -> std::ffi::OsString {
    component
        .map(|c| c.as_os_str().to_os_string())
        .unwrap_or_default()
}

/// Canonicalize the deepest existing prefix, then reattach the not-yet-
/// existing suffix lexically. This resolves symlinks where filesystem
/// identity exists without pretending a missing suffix has one.
pub(crate) fn canonicalize_with_missing(path: &Path) -> std::io::Result<PathBuf> {
    fn resolve_once(path: &Path, depth: usize) -> std::io::Result<PathBuf> {
        let mut cur: PathBuf = path.components().collect();
        let mut missing = Vec::new();
        loop {
            if cur.try_exists()? {
                cur = cur.canonicalize()?;
                break;
            }
            // A broken symlink still has resolution semantics once its target
            // appears. Resolve it deliberately instead of treating the link
            // itself as a missing lexical component.
            match std::fs::symlink_metadata(&cur) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    if depth >= 40 {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "symlink resolution depth exceeded",
                        ));
                    }
                    let target = std::fs::read_link(&cur)?;
                    let resolved = if target.is_absolute() {
                        target
                    } else {
                        cur.parent().unwrap_or(path).join(target)
                    };
                    cur = resolve_once(&resolved, depth + 1)?;
                    break;
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            let last = cur.components().next_back();
            match last {
                Some(Component::Normal(_)) | Some(Component::ParentDir) => {
                    missing.push(component_os(last));
                    if !cur.pop() {
                        break;
                    }
                }
                _ => break,
            }
        }
        for name in missing.into_iter().rev() {
            cur.push(name);
        }
        Ok(collapse_lexically(&cur))
    }
    // Lexically collapsing a missing suffix can expose a different real
    // path (`missing/../link/x` becomes `link/x`) whose components were
    // not resolvable on the first pass because `missing` did not exist yet.
    // Re-resolve to a fixed point so an already existing link cannot hide
    // behind such self-bootstrapping parent arithmetic.
    let mut current = resolve_once(path, 0)?;
    for _ in 0..40 {
        let next = resolve_once(&current, 0)?;
        if next == current {
            return Ok(next);
        }
        current = next;
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "path resolution did not converge",
    ))
}

/// Unicode/case-normalized components of `path` after resolving every
/// existing component that can be resolved.
pub(crate) fn canonical_parts(path: &Path) -> std::io::Result<Vec<String>> {
    canonicalize_with_missing(path).map(|p| normalized_parts(&p))
}

/// Remove only the Windows drive-letter verbatim prefix (`\\?\C:\` →
/// `C:\`). UNC verbatim paths keep their prefix: stripping it would change
/// how the path resolves.
pub fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str()
            && let Some(rest) = s.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return PathBuf::from(rest);
        }
    }
    path
}

/// `canonicalize`, then put drive-letter paths in display form.
pub fn canonical_display(root: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(root).map(strip_verbatim)
}

/// Narrow macOS-only platform policy: rewrite a leading `/tmp`, `/var` or
/// `/etc` component when it really is a symlink (macOS aliases them into
/// `/private`). Exactly that component is replaced by its link target; every
/// other component of the spelling is preserved verbatim, so a user-planted
/// symlink can never be flattened by this normalization. On every other
/// platform this is a strict no-op.
#[cfg(target_os = "macos")]
pub(crate) fn normalize_system_aliases(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    let mut components = path.components();
    let mut rewritten = Vec::new();
    for component in components.by_ref() {
        out.push(component.as_os_str());
        rewritten.push(component);
        if rewritten.len() == 2
            && matches!(rewritten[0], Component::RootDir)
            && let Component::Normal(name) = component
            && matches!(name.to_str(), Some("tmp") | Some("var") | Some("etc"))
            && let Ok(meta) = std::fs::symlink_metadata(&out)
            && meta.file_type().is_symlink()
            && let Ok(target) = std::fs::read_link(&out)
        {
            out = if target.is_absolute() {
                target
            } else {
                Path::new("/").join(target)
            };
        }
    }
    out
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn normalize_system_aliases(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// The first symlink component in a spelling, checked with no-follow
/// `lstat` semantics on each progressive prefix. Non-existent tails pass:
/// process adapters re-check at run time, so this is their early typed
/// evidence rather than a race-proof authoritative check.
pub(crate) fn symlink_component(path: &Path) -> Option<PathBuf> {
    let mut progressive = PathBuf::new();
    for component in path.components() {
        progressive.push(component.as_os_str());
        if matches!(
            component,
            Component::RootDir | Component::CurDir | Component::ParentDir
        ) {
            continue;
        }
        match std::fs::symlink_metadata(&progressive) {
            Ok(meta) if meta.file_type().is_symlink() => return Some(progressive),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    None
}

pub(crate) fn publication_sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut sibling = path.as_os_str().to_os_string();
    sibling.push(suffix);
    PathBuf::from(sibling)
}

pub(crate) fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Resolve filesystem aliases in every existing component, then compare the
/// resulting physical spellings byte-for-byte. Unlike `canonical_parts`, this
/// deliberately applies no blanket Unicode/case folding: case-insensitive or
/// normalization-insensitive volumes expose aliases through canonicalization,
/// while distinct spellings on case-sensitive volumes remain distinct. The
/// caller keeps the no-follow boundary by validating the spelled paths first;
/// this resolution is comparison evidence only and must not replace them.
pub(crate) fn canonical_paths_overlap(a: &Path, b: &Path) -> std::io::Result<bool> {
    let a = canonicalize_with_missing(a)?;
    let b = canonicalize_with_missing(b)?;
    Ok(paths_overlap(&a, &b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_display_round_trips_an_ordinary_directory() {
        let t = tempfile::tempdir().unwrap();
        let p = canonical_display(t.path()).unwrap();
        assert!(p.is_absolute());
        #[cfg(windows)]
        assert!(!p.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(p, strip_verbatim(std::fs::canonicalize(t.path()).unwrap()));
    }

    #[cfg(windows)]
    #[test]
    fn only_drive_letter_verbatim_prefixes_are_stripped() {
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\C:\work\site")),
            PathBuf::from(r"C:\work\site")
        );
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\UNC\server\share\site")),
            PathBuf::from(r"\\?\UNC\server\share\site")
        );
    }
}
