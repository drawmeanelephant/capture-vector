use super::{LabTranscript, StubLabError};
use std::io;
use std::path::{Path, PathBuf};

pub(super) const OUTPUT_MARKER: &str = ".boris-migration-lab-output";
pub(super) const INSTAGRAM_OUTPUT_MARKER: &str = ".boris-instagram-migration-owned";

// Publication-backed modes write a complete owned sibling stage, then
// rename it into place. They may write into an absent or empty output, and
// they may replace a non-empty output only when its marker is byte-identical
// to the capture's owner marker. Post-commit backup-cleanup rollback is
// best-effort and pinned-faithful rather than atomic: once deletion of the
// previous backup starts, `BackupCleanupFailed` can leave a partially
// deleted previous tree in the final output. Modes without a marker write
// directly, as the pinned non-publication modes do.
pub(super) const STAGE_SUFFIX: &str = ".boris-migration-lab-stage";
pub(super) const BACKUP_SUFFIX: &str = ".boris-migration-lab-prev";

pub(super) fn publication_sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut sibling = path.as_os_str().to_os_string();
    sibling.push(suffix);
    PathBuf::from(sibling)
}

fn reject_symlink_along(path: &Path) -> Result<(), StubLabError> {
    for ancestor in path.ancestors() {
        if let Ok(meta) = std::fs::symlink_metadata(ancestor)
            && meta.file_type().is_symlink()
        {
            return Err(StubLabError::OutputSymlink(ancestor.to_path_buf()));
        }
    }
    Ok(())
}

fn metadata_if_present(path: &Path) -> Result<Option<std::fs::Metadata>, StubLabError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StubLabError::Io(e)),
    }
}

fn path_exists(path: &Path) -> Result<bool, StubLabError> {
    Ok(metadata_if_present(path)?.is_some())
}

fn directory_exists(path: &Path) -> Result<bool, StubLabError> {
    Ok(metadata_if_present(path)?.is_some_and(|meta| meta.is_dir()))
}

fn directory_is_empty(path: &Path) -> Result<bool, StubLabError> {
    Ok(std::fs::read_dir(path)
        .map_err(StubLabError::Io)?
        .next()
        .is_none())
}

fn is_owned_directory(path: &Path, marker_name: &str, marker: &[u8]) -> bool {
    std::fs::read(path.join(marker_name))
        .map(|found| found == marker)
        .unwrap_or(false)
}

/// The publication discipline a captured mode uses. Most publication-backed
/// modes share `publication.zig`; Instagram carries its own marker, sibling
/// names, and best-effort backup cleanup at the pinned commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PublicationShape {
    Shared,
    Instagram,
}

impl PublicationShape {
    fn marker_name(self) -> &'static str {
        match self {
            Self::Shared => OUTPUT_MARKER,
            Self::Instagram => INSTAGRAM_OUTPUT_MARKER,
        }
    }

    fn stage_suffix(self) -> &'static str {
        match self {
            Self::Shared => STAGE_SUFFIX,
            Self::Instagram => ".instagram-stage",
        }
    }

    fn backup_suffix(self) -> &'static str {
        match self {
            Self::Shared => BACKUP_SUFFIX,
            Self::Instagram => ".instagram-backup",
        }
    }

    fn strict_backup_ownership(self) -> bool {
        matches!(self, Self::Shared)
    }
}

pub(super) fn transcript_publication(t: &LabTranscript) -> Option<(PublicationShape, &[u8])> {
    if let Some(marker) = t.out.get(OUTPUT_MARKER) {
        Some((PublicationShape::Shared, marker))
    } else {
        t.out
            .get(INSTAGRAM_OUTPUT_MARKER)
            .map(|marker| (PublicationShape::Instagram, marker.as_slice()))
    }
}

#[derive(Debug, Clone, Copy)]
enum SiblingKind {
    Stage,
    Backup,
}

impl SiblingKind {
    fn ownership_error(self, path: PathBuf) -> StubLabError {
        match self {
            Self::Stage => StubLabError::StageNotOwned(path),
            Self::Backup => StubLabError::BackupNotOwned(path),
        }
    }
}

pub(super) fn remove_tree(path: &Path) -> io::Result<()> {
    std::fs::remove_dir_all(path)
}

fn delete_owned_if_present(
    path: &Path,
    shape: PublicationShape,
    marker: &[u8],
    kind: SiblingKind,
) -> Result<(), StubLabError> {
    delete_owned_if_present_with(path, shape, marker, kind, &remove_tree)
}

fn delete_owned_if_present_with(
    path: &Path,
    shape: PublicationShape,
    marker: &[u8],
    kind: SiblingKind,
    remove_tree: &dyn Fn(&Path) -> io::Result<()>,
) -> Result<(), StubLabError> {
    let Some(meta) = metadata_if_present(path)? else {
        return Ok(());
    };
    if !meta.is_dir() {
        return Err(kind.ownership_error(path.to_path_buf()));
    }
    let owned = is_owned_directory(path, shape.marker_name(), marker);
    let empty_unowned_stage = shape == PublicationShape::Instagram
        && matches!(kind, SiblingKind::Stage)
        && directory_is_empty(path)?;
    if !owned && !empty_unowned_stage {
        return Err(kind.ownership_error(path.to_path_buf()));
    }
    remove_tree(path).map_err(|source| StubLabError::StageCleanupFailed {
        path: path.to_path_buf(),
        source,
    })
}

struct Publication {
    final_path: PathBuf,
    stage_path: PathBuf,
    backup_path: PathBuf,
    shape: PublicationShape,
    marker: Vec<u8>,
    active: bool,
}

impl Publication {
    fn begin(out: &Path, shape: PublicationShape, marker: &[u8]) -> Result<Self, StubLabError> {
        let stage_path = publication_sibling(out, shape.stage_suffix());
        let backup_path = publication_sibling(out, shape.backup_suffix());
        reject_symlink_along(out)?;
        reject_symlink_along(&stage_path)?;
        reject_symlink_along(&backup_path)?;
        let mut publication = Self {
            final_path: out.to_path_buf(),
            stage_path,
            backup_path,
            shape,
            marker: marker.to_vec(),
            active: true,
        };
        if let Err(err) = publication.prepare() {
            publication.abandon();
            return Err(err);
        }
        Ok(publication)
    }

    fn prepare(&mut self) -> Result<(), StubLabError> {
        if let Some(meta) = metadata_if_present(&self.final_path)? {
            if !meta.is_dir() {
                return Err(StubLabError::OutputNotDirectory(self.final_path.clone()));
            }
            if !directory_is_empty(&self.final_path)?
                && !is_owned_directory(&self.final_path, self.shape.marker_name(), &self.marker)
            {
                return Err(StubLabError::OutputNotOwned(self.final_path.clone()));
            }
        }
        delete_owned_if_present(
            &self.stage_path,
            self.shape,
            &self.marker,
            SiblingKind::Stage,
        )?;
        std::fs::create_dir_all(&self.stage_path).map_err(StubLabError::Io)?;
        std::fs::write(self.stage_path.join(self.shape.marker_name()), &self.marker)
            .map_err(StubLabError::Io)
    }

    fn abandon(&mut self) {
        if self.active
            && is_owned_directory(&self.stage_path, self.shape.marker_name(), &self.marker)
        {
            let _ = std::fs::remove_dir_all(&self.stage_path);
        }
        self.active = false;
    }

    fn commit_with_remover(
        &mut self,
        remove_tree: &dyn Fn(&Path) -> io::Result<()>,
    ) -> Result<(), StubLabError> {
        if self.shape.strict_backup_ownership() {
            delete_owned_if_present_with(
                &self.backup_path,
                self.shape,
                &self.marker,
                SiblingKind::Backup,
                remove_tree,
            )?;
        } else if directory_exists(&self.backup_path)? {
            let _ = remove_tree(&self.backup_path);
        }
        let mut moved_previous = false;
        if directory_exists(&self.final_path)? {
            std::fs::rename(&self.final_path, &self.backup_path).map_err(StubLabError::Io)?;
            moved_previous = true;
        } else if path_exists(&self.final_path)? {
            return Err(StubLabError::OutputNotDirectory(self.final_path.clone()));
        }

        if let Err(source) = std::fs::rename(&self.stage_path, &self.final_path) {
            if moved_previous && std::fs::rename(&self.backup_path, &self.final_path).is_err() {
                return Err(StubLabError::PublishRollbackFailed(self.final_path.clone()));
            }
            return Err(StubLabError::Io(source));
        }
        self.active = false;

        if moved_previous && !self.shape.strict_backup_ownership() {
            let _ = remove_tree(&self.backup_path);
        } else if moved_previous && let Err(source) = remove_tree(&self.backup_path) {
            if std::fs::rename(&self.final_path, &self.stage_path).is_err() {
                return Err(StubLabError::BackupCleanupFailed {
                    path: self.backup_path.clone(),
                    source,
                });
            }
            if std::fs::rename(&self.backup_path, &self.final_path).is_err() {
                if std::fs::rename(&self.stage_path, &self.final_path).is_err() {
                    return Err(StubLabError::PublishRollbackFailed(self.final_path.clone()));
                }
                return Err(StubLabError::BackupCleanupFailed {
                    path: self.backup_path.clone(),
                    source,
                });
            }
            self.active = true;
            return Err(StubLabError::BackupCleanupFailed {
                path: self.backup_path.clone(),
                source,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn publish_with_writer(
    out: &Path,
    marker: &[u8],
    write_stage: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), StubLabError> {
    publish_with_writer_and_remover(
        out,
        PublicationShape::Shared,
        marker,
        write_stage,
        &remove_tree,
    )
}

pub(super) fn publish_with_writer_and_remover(
    out: &Path,
    shape: PublicationShape,
    marker: &[u8],
    write_stage: impl FnOnce(&Path) -> io::Result<()>,
    remove_tree: &dyn Fn(&Path) -> io::Result<()>,
) -> Result<(), StubLabError> {
    let mut publication = Publication::begin(out, shape, marker)?;
    let result = match write_stage(&publication.stage_path) {
        Err(e) => Err(StubLabError::Io(e)),
        Ok(()) => publication.commit_with_remover(remove_tree),
    };
    if result.is_err() {
        publication.abandon();
    }
    result
}
