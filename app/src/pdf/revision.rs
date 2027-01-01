#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{fs, io, path::Path, time::SystemTime};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) struct CachedPdfRevision {
    bytes: u64,
    modified: SystemTime,
    #[cfg(any(unix, windows))]
    file_identity: (u64, u64),
    #[cfg(unix)]
    changed_at: (i64, i64),
}

impl CachedPdfRevision {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        return Self::from_file(&fs::File::open(path)?);

        #[cfg(not(windows))]
        Self::from_metadata(&fs::metadata(path)?)
    }

    // Outlines and thumbnails must reject non-regular files before reading them.
    pub(crate) fn read_regular(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        return Self::from_file(&super::open_pdf_file(path)?);

        #[cfg(not(windows))]
        Self::from_metadata(&super::regular_file_metadata(path)?)
    }

    // Unix directory metadata already contains the ID. Windows needs a handle.
    pub(crate) fn at_path(_path: &Path, _metadata: &fs::Metadata) -> io::Result<Self> {
        #[cfg(windows)]
        {
            Self::read(_path)
        }

        #[cfg(not(windows))]
        Self::from_metadata(_metadata)
    }

    pub(crate) fn from_file(file: &fs::File) -> io::Result<Self> {
        let metadata = file.metadata()?;

        #[cfg(windows)]
        {
            let info = winapi_util::file::information(file)?;

            Ok(Self {
                bytes: metadata.len(),
                modified: metadata.modified()?,
                file_identity: (info.volume_serial_number(), info.file_index()),
            })
        }

        #[cfg(not(windows))]
        Self::from_metadata(&metadata)
    }

    #[cfg(not(windows))]
    pub(crate) fn from_metadata(metadata: &fs::Metadata) -> io::Result<Self> {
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
