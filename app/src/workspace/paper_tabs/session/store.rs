use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use tempfile::NamedTempFile;

use super::Checkpoint;
use crate::workspace::workspace_state::profile_path;

const FILE: &str = "session.json";
// Bound startup work even if another program replaces the checkpoint.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(in crate::workspace) struct Session {
    pub(in crate::workspace) note: Option<crate::paper::PaperId>,
    original: Revision,
    pub(super) interacted: bool,
    pub(super) pending: Option<Checkpoint>,
}

#[derive(PartialEq)]
enum Revision {
    Missing,
    Snapshot(blake3::Hash),
    Oversized(u64, std::time::SystemTime),
}

impl Session {
    pub(in crate::workspace) fn load(library: &Path) -> io::Result<Self> {
        let (original, bytes) = read_checkpoint(library)?;
        let pending = bytes
            .as_deref()
            .and_then(|data| serde_json::from_slice(data).ok());

        Ok(Self {
            note: None,
            original,
            interacted: false,
            pending,
        })
    }

    pub(super) fn commit(&self, library: &Path, checkpoint: &Checkpoint) -> io::Result<()> {
        let path = profile_path(library, FILE);
        let directory = path.parent().expect("session path has a parent");
        fs::create_dir_all(directory)?;

        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;

        // Another window may have closed tabs since we started. Never overwrite its snapshot.
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Ok(()),
            Err(fs::TryLockError::Error(error)) => return Err(error),
        }

        let (current, _) = read_checkpoint(library)?;
        if current != self.original {
            return Ok(());
        }

        let bytes = serde_json::to_vec(checkpoint)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::other("Workspace checkpoint is too large"));
        }

        let mut staged = NamedTempFile::new_in(directory)?;
        staged.write_all(&bytes)?;
        staged.as_file().sync_all()?;
        staged.persist(path)?;
        Ok(())
    }
}

fn read_checkpoint(library: &Path) -> io::Result<(Revision, Option<Vec<u8>>)> {
    let path = profile_path(library, FILE);
    match fs::symlink_metadata(&path) {
        Ok(info) if info.is_file() && info.len() > MAX_BYTES => {
            return Ok((Revision::Oversized(info.len(), info.modified()?), None));
        }
        Ok(info) if !info.is_file() => {
            return Err(io::Error::other("Invalid workspace checkpoint"));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Revision::Missing, None));
        }
        Err(error) => return Err(error),
        Ok(_) => {}
    }

    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Revision::Missing, None));
        }
        Err(error) => return Err(error),
    };

    let mut data = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("Workspace checkpoint is too large"));
    }

    Ok((Revision::Snapshot(blake3::hash(&data)), Some(data)))
}
