use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use super::Progress;
use crate::paper::PaperId;
use crate::pdf::{self, PdfCache};

const RDF_LIMIT: u64 = 64 * 1024 * 1024;
const PDF_LIMIT: u64 = 512 * 1024 * 1024;

pub(super) fn export(path: &Path) -> io::Result<(PathBuf, String)> {
    let Some(name) = path.file_name() else {
        return Err(io::Error::other("Select a Zotero RDF file"));
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let root = parent.canonicalize()?;
    let file = open_regular(&root.join(name))?;
    let mut xml = String::new();
    file.take(RDF_LIMIT + 1).read_to_string(&mut xml)?;
    if xml.len() as u64 > RDF_LIMIT {
        return Err(io::Error::other(
            "RDF exceeds 64 MiB. Export a smaller collection",
        ));
    }

    Ok((root, xml))
}

fn open_regular(path: &Path) -> io::Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::other("Expected a regular file without links"));
    }

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use nix::libc;
        use std::os::unix::fs::OpenOptionsExt;

        #[cfg(target_os = "macos")]
        let flags = libc::O_NONBLOCK | libc::O_NOFOLLOW_ANY;
        #[cfg(not(target_os = "macos"))]
        let flags = libc::O_NONBLOCK | libc::O_NOFOLLOW;
        options.custom_flags(flags);
    }

    let file = options.open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if opened.nlink() != 1 || opened.ino() != metadata.ino() || opened.dev() != metadata.dev() {
            return Err(io::Error::other("Linked or changed file"));
        }
    }
    #[cfg(windows)]
    verify_open_file(path, &file)?;

    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;

        let actual = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        if actual != path {
            return Err(io::Error::other("File outside export"));
        }
    }
    Ok(file)
}

#[cfg(windows)]
fn verify_open_file(path: &Path, file: &File) -> io::Result<()> {
    use winapi_util::file::information;

    let canonical = path.canonicalize()?;
    if !canonical.as_os_str().eq_ignore_ascii_case(path.as_os_str()) {
        return Err(io::Error::other("File outside export"));
    }

    // A directory may have been redirected only while opening the attachment.
    let opened = information(file)?;
    let current = information(File::open(canonical)?)?;
    if opened.number_of_links() != 1
        || opened.volume_serial_number() != current.volume_serial_number()
        || opened.file_index() != current.file_index()
    {
        return Err(io::Error::other("Linked or changed file"));
    }

    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_import_rejects_a_handle_from_another_directory() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().canonicalize().unwrap().join("files");
    fs::create_dir(&directory).unwrap();
    let path = directory.join("paper.pdf");
    let outside = root.path().join("paper.pdf");
    fs::write(&outside, b"outside").unwrap();
    let opened = File::open(&outside).unwrap();

    // Model the original directory being restored before validation.
    fs::write(&path, b"current").unwrap();

    assert!(verify_open_file(&path, &opened).is_err());
    assert!(open_regular(&path).is_ok());
}

fn attachment(root: &Path, reference: &str) -> io::Result<File> {
    let unsafe_path = || io::Error::other("Unsafe PDF path. Use files/ beside the RDF");
    let mut parts = reference.split('/').peekable();
    if parts.next() != Some("files") || parts.peek().is_none() {
        return Err(unsafe_path());
    }

    let mut components = Vec::new();
    for part in parts {
        let part = percent_encoding::percent_decode_str(part)
            .decode_utf8()
            .map_err(|_| unsafe_path())?;
        if matches!(part.as_ref(), "" | "." | "..")
            || part.contains(['/', '\\', ':'])
            || part.contains(char::is_control)
        {
            return Err(unsafe_path());
        }
        components.push(part);
    }

    let mut path = root.join("files");
    for component in components {
        if !fs::symlink_metadata(&path)?.is_dir() {
            return Err(unsafe_path());
        }
        path.push(component.as_ref());
    }
    open_regular(&path)
}

// Stage and validate the actual bytes. Confirmation must find the same
// content again, even if the export was moved or edited during review.
fn stage(
    root: &Path,
    reference: &str,
    mut staged: NamedTempFile,
    progress: &Progress,
) -> io::Result<(NamedTempFile, String)> {
    let mut source = attachment(root, reference).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            let path = percent_encoding::percent_decode_str(reference).decode_utf8_lossy();
            return io::Error::new(
                error.kind(),
                format!("Restore {path} beside the RDF or export with files again"),
            );
        }
        error
    })?;
    let mut digest = blake3::Hasher::new();
    let mut buffer = [0; 32 * 1024];
    let mut size = 0;
    loop {
        progress.check()?;
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        if size == 0 && !buffer[..count].starts_with(b"%PDF-") {
            return Err(io::Error::other("Invalid PDF header"));
        }
        size += count as u64;
        if size > PDF_LIMIT {
            return Err(io::Error::other("PDF exceeds 512 MiB"));
        }

        digest.update(&buffer[..count]);
        staged.write_all(&buffer[..count])?;
    }
    if size == 0 {
        return Err(io::Error::other("Empty PDF"));
    }
    Ok((staged, digest.finalize().to_string()))
}

pub(super) fn inspect(root: &Path, reference: &str, progress: &Progress) -> io::Result<String> {
    let (staged, digest) = stage(root, reference, NamedTempFile::new()?, progress)?;
    pdf::validate_cached_pdf(staged.path()).map_err(|_| io::Error::other("Unreadable PDF"))?;
    Ok(digest)
}

pub(super) fn verify_saved(cache: &PdfCache, id: &PaperId) -> io::Result<()> {
    let PaperId::Zotero {
        pdf_digest: Some(expected),
        ..
    } = id
    else {
        return Err(io::Error::other("Expected a Zotero PDF edition"));
    };
    let path = cache.cached_path(id)?;
    verify_copy(&path, expected)
}

fn verify_copy(path: &Path, expected: &str) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new(".")).canonicalize()?;
    let file = open_regular(&parent.join(path.file_name().unwrap_or_default()))?;
    let mut digest = blake3::Hasher::new();
    digest.update_reader(file.take(PDF_LIMIT + 1))?;
    if digest.finalize().to_hex().as_str() != expected {
        return Err(io::Error::other(
            "Saved PDF differs. Check the local copy before retrying",
        ));
    }
    Ok(())
}

pub(super) fn install(
    cache: &PdfCache,
    id: &PaperId,
    root: &Path,
    reference: &str,
    progress: &Progress,
) -> io::Result<bool> {
    let PaperId::Zotero {
        pdf_digest: Some(expected),
        ..
    } = id
    else {
        return Err(io::Error::other("Expected a Zotero PDF edition"));
    };

    let path = cache.cached_path(id)?;
    if path.try_exists()? {
        return verify_copy(&path, expected).map(|()| false);
    }

    fs::create_dir_all(cache.directory())?;
    let temp = NamedTempFile::new_in(cache.directory())?;
    let (staged, digest) = stage(root, reference, temp, progress)?;
    if &digest != expected {
        return Err(io::Error::other("PDF changed since review. Review again"));
    }
    staged.as_file().sync_all()?;
    progress.check()?;
    match staged.persist_noclobber(&path) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            verify_copy(&path, expected).map(|()| false)
        }
        Err(error) => Err(error.error),
    }
}
