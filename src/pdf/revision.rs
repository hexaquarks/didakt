#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{fs, io, path::Path, time::SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CachedPdfRevision {
    bytes: u64,
    modified: SystemTime,
    #[cfg(unix)]
    file_identity: (u64, u64),
    #[cfg(unix)]
    changed_at: (i64, i64),
}

impl CachedPdfRevision {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        Self::from_metadata(&fs::metadata(path)?)
    }

    pub(super) fn from_metadata(metadata: &fs::Metadata) -> io::Result<Self> {
        Ok(Self {
            bytes: metadata.len(),
            modified: metadata.modified()?,
            // Replacements can preserve size and mtime. Change time also guards inode reuse.
            #[cfg(unix)]
            file_identity: (metadata.dev(), metadata.ino()),
            #[cfg(unix)]
            changed_at: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    pub(super) fn check_path(self, path: &Path) -> io::Result<()> {
        self.check_revision(Self::read(path)?)
    }

    pub(super) fn check_revision(self, current: Self) -> io::Result<()> {
        if current == self {
            return Ok(());
        }

        Err(io::Error::other("PDF changed while open"))
    }
}
