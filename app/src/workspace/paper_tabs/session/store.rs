use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use super::Checkpoint;
use crate::workspace::workspace_state::{profile_path, save};

const FILE: &str = "session.json";
// Bound startup work even if another program replaces the checkpoint.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(in crate::workspace) struct Session {
    pub(in crate::workspace) note: Option<crate::paper::PaperId>,
    original: Option<blake3::Hash>,
    pub(super) pending: Option<Checkpoint>,
}

impl Session {
    pub(in crate::workspace) fn load(library: &Path) -> io::Result<Self> {
        let bytes = read_checkpoint(library)?;
        let pending = bytes
            .as_deref()
            .and_then(|data| serde_json::from_slice(data).ok());

        Ok(Self {
            note: None,
            original: bytes.map(|data| blake3::hash(&data)),
            pending,
        })
    }

    pub(super) fn commit(&self, library: &Path, checkpoint: &Checkpoint) -> io::Result<()> {
        let path = profile_path(library, FILE);
        fs::create_dir_all(path.parent().expect("session path has a parent"))?;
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
        let current = read_checkpoint(library)?.map(|data| blake3::hash(&data));
        if current != self.original {
            return Ok(());
        }

        save(&path, checkpoint)
    }
}

fn read_checkpoint(library: &Path) -> io::Result<Option<Vec<u8>>> {
    let path = profile_path(library, FILE);
    match fs::symlink_metadata(&path) {
        Ok(info) if !info.is_file() || info.len() > MAX_BYTES => {
            return Err(io::Error::other("Invalid workspace checkpoint"));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(_) => {}
    }

    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };

    let mut data = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("Workspace checkpoint is too large"));
    }

    Ok(Some(data))
}
