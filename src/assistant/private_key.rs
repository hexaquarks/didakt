use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use rustix::process::geteuid;
use secrecy::{ExposeSecret, SecretString};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use super::super::provider_profile::{Keychain, MAX_API_KEY_BYTES, validate_key};
use super::{AssistantError, Profile};
use AssistantError::PrivateKeyFile;

// Reject extra permissions, including special mode bits, even on an existing file.
const DIRECTORY_MODE: Mode = Mode::RWXU;
const FILE_MODE: Mode = Mode::RUSR.union(Mode::WUSR);

pub(super) struct PrivateKey {
    path: PathBuf,
    _directory: File,
}

impl PrivateKey {
    pub(super) fn open(
        home: Option<&Path>,
        path: Option<&Path>,
        profile: &Profile,
        create: bool,
    ) -> Result<Self, AssistantError> {
        let home = home.ok_or(PrivateKeyFile)?;
        let path = path.ok_or(PrivateKeyFile)?;
        let library = path.parent().and_then(Path::parent).ok_or(PrivateKeyFile)?;
        let directory = home.join(".didakt-keys");
        let account = Keychain::new(Some(path)).account(profile.provider)?;
        let revision = profile.credential_revision.ok_or(PrivateKeyFile)?;

        check_location(home, library, &directory).map_err(|_| PrivateKeyFile)?;
        if create {
            match fs::DirBuilder::new()
                .mode(DIRECTORY_MODE.bits() as _)
                .create(&directory)
            {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(PrivateKeyFile),
            }
        }

        let handle = File::options()
            .read(true)
            .custom_flags((OFlags::DIRECTORY | OFlags::NOFOLLOW).bits() as i32)
            .open(&directory)
            .map_err(|_| PrivateKeyFile)?;
        let metadata = handle.metadata().map_err(|_| PrivateKeyFile)?;
        if !metadata.is_dir() || !private(&metadata, DIRECTORY_MODE) {
            return Err(PrivateKeyFile);
        }

        // Keep tempfile and all subsequent operations inside the verified Linux directory,
        // even if its name is replaced after the ownership check.
        #[cfg(target_os = "linux")]
        let directory = {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
        };

        Ok(Self {
            path: directory.join(format!("{account}-{revision}")),
            _directory: handle,
        })
    }

    pub(super) fn read(&self) -> Result<SecretString, AssistantError> {
        let file = File::options()
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
            .open(&self.path)
            .map_err(|_| PrivateKeyFile)?;
        check_file(&file)?;

        let mut bytes = Zeroizing::new(String::with_capacity(MAX_API_KEY_BYTES + 1));
        file.take((MAX_API_KEY_BYTES + 1) as u64)
            .read_to_string(&mut bytes)
            .map_err(|_| PrivateKeyFile)?;

        let key = SecretString::from(std::mem::take(&mut *bytes));
        validate_key(&key).map_err(|_| PrivateKeyFile)?;
        Ok(key)
    }

    // The profile lock serializes writers. Only the committed revision can select this file.
    pub(super) fn write(&self, key: &SecretString) -> Result<(), AssistantError> {
        validate_key(key)?;
        let mut staging = NamedTempFile::new_in(self.path.parent().ok_or(PrivateKeyFile)?)
            .map_err(|_| PrivateKeyFile)?;
        check_file(staging.as_file())?;
        staging
            .write_all(key.expose_secret().as_bytes())
            .map_err(|_| PrivateKeyFile)?;
        staging.as_file().sync_all().map_err(|_| PrivateKeyFile)?;
        staging
            .persist_noclobber(&self.path)
            .map_err(|_| PrivateKeyFile)?;

        Ok(())
    }

    pub(super) fn remove(&self) -> Result<(), AssistantError> {
        fs::remove_file(&self.path).map_err(|_| PrivateKeyFile)
    }
}

fn check_location(home: &Path, library: &Path, directory: &Path) -> io::Result<()> {
    let metadata = home.symlink_metadata()?;
    let writable_by_others = Mode::WGRP | Mode::WOTH;

    let cwd = std::env::current_dir()?;
    let inside_project = home.ancestors().any(|parent| parent.join(".git").exists())
        || (cwd.parent().is_some() && home != cwd && directory.starts_with(cwd));

    if home.canonicalize()? != home
        || !metadata.is_dir()
        || metadata.uid() != geteuid().as_raw()
        || Mode::from_raw_mode(metadata.mode() as _).intersects(writable_by_others)
        || directory.starts_with(library.canonicalize()?)
        || inside_project
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }

    Ok(())
}

fn private(metadata: &fs::Metadata, expected: Mode) -> bool {
    metadata.uid() == geteuid().as_raw() && Mode::from_raw_mode(metadata.mode() as _) == expected
}

fn check_file(file: &File) -> Result<(), AssistantError> {
    let metadata = file.metadata().map_err(|_| PrivateKeyFile)?;
    if !metadata.is_file() || metadata.nlink() != 1 || !private(&metadata, FILE_MODE) {
        return Err(PrivateKeyFile);
    }

    Ok(())
}
