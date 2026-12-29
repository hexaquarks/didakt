use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use rustix::process::geteuid;
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroizing;

use super::super::provider_profile::{Keychain, MAX_API_KEY_BYTES, validate_key};
use super::{AssistantError, KeySource, Profile};
use AssistantError::PrivateKeyFile;

// Reject extra permissions, including special mode bits, even on an existing file.
const DIRECTORY_MODE: Mode = Mode::RWXU;
const FILE_MODE: Mode = Mode::RUSR.union(Mode::WUSR);

pub(super) struct PrivateKey {
    path: PathBuf,
    directory: File,
}

// Aliases of a whole library are valid. Linking only its preferences
// directory would let a different library read or retire the same keys.
fn private_preferences(path: &Path) -> Result<&Path, AssistantError> {
    let directory = path.parent().ok_or(PrivateKeyFile)?;
    let metadata = directory.symlink_metadata().map_err(|_| PrivateKeyFile)?;
    if metadata.is_symlink() {
        return Err(AssistantError::LinkedPreferences);
    }

    if !metadata.is_dir() {
        return Err(PrivateKeyFile);
    }

    Ok(directory)
}

impl PrivateKey {
    pub(super) fn open(
        home: Option<&Path>,
        path: Option<&Path>,
        profile: &Profile,
        create: bool,
    ) -> Result<Self, AssistantError> {
        Self::open_if_present(home, path, profile, create)?.ok_or(AssistantError::MissingApiKey)
    }

    fn open_if_present(
        home: Option<&Path>,
        path: Option<&Path>,
        profile: &Profile,
        create: bool,
    ) -> Result<Option<Self>, AssistantError> {
        // A copied Linux profile has no backing file on macOS. Linux must
        // still verify its home before treating a key as absent.
        if !cfg!(target_os = "linux") && home.is_none() && !create {
            return Ok(None);
        }

        let home = home.ok_or(PrivateKeyFile)?;
        let path = path.ok_or(PrivateKeyFile)?;

        // Canonicalize only the library root. The profile itself may not exist yet.
        let preferences = private_preferences(path)?;
        let library = preferences.parent().ok_or(PrivateKeyFile)?;
        let canonical = library.canonicalize().map_err(|_| PrivateKeyFile)?;
        let relative = path.strip_prefix(library).map_err(|_| PrivateKeyFile)?;
        let profile_path = canonical.join(relative);

        let directory = home.join(".didakt-keys");
        let account = Keychain::new(Some(&profile_path)).account(profile.provider)?;
        let revision = profile.credential_revision.ok_or(PrivateKeyFile)?;

        check_location(home, library, &directory)?;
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

        let handle = match File::options()
            .read(true)
            .custom_flags((OFlags::DIRECTORY | OFlags::NOFOLLOW).bits() as i32)
            .open(&directory)
        {
            Ok(handle) => handle,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(PrivateKeyFile),
        };
        let metadata = handle.metadata().map_err(|_| PrivateKeyFile)?;
        if !metadata.is_dir() || !private(&metadata, DIRECTORY_MODE) {
            return Err(PrivateKeyFile);
        }

        // A previous mkdir may still be visible after a failed home directory sync.
        if create {
            super::sync_parent(&directory).map_err(|_| PrivateKeyFile)?;
        }

        // Keep operations inside the verified Linux directory,
        // even if its name is replaced after the ownership check.
        #[cfg(target_os = "linux")]
        let directory = {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
        };

        reject_checkout(&directory)?;

        Ok(Some(Self {
            path: directory.join(format!("{account}-{revision}")),
            directory: handle,
        }))
    }

    pub(super) fn read(&self) -> Result<SecretString, AssistantError> {
        let file = File::options()
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
            .open(&self.path)
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => AssistantError::MissingApiKey,
                _ => PrivateKeyFile,
            })?;
        check_file(&file)?;

        let mut bytes = Zeroizing::new(String::with_capacity(MAX_API_KEY_BYTES + 1));
        file.take((MAX_API_KEY_BYTES + 1) as u64)
            .read_to_string(&mut bytes)
            .map_err(|error| match error.kind() {
                io::ErrorKind::InvalidData => AssistantError::InvalidPrivateKey,
                _ => PrivateKeyFile,
            })?;

        let key = SecretString::from(std::mem::take(&mut *bytes));
        validate_key(&key).map_err(|_| AssistantError::InvalidPrivateKey)?;
        Ok(key)
    }

    pub(super) fn write(&self, key: &SecretString) -> Result<(), AssistantError> {
        self.write_and_sync(key, File::sync_all)
    }

    fn write_and_sync(
        &self,
        key: &SecretString,
        sync: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<(), AssistantError> {
        validate_key(key)?;

        // This unique revision is already recorded for crash recovery. Publish it
        // only by atomically replacing the profile after these writes complete.
        let mut staging = File::options()
            .create_new(true)
            .write(true)
            .mode(FILE_MODE.bits() as _)
            .open(&self.path)
            .map_err(|_| PrivateKeyFile)?;
        check_file(&staging)?;

        let result = staging
            .write_all(key.expose_secret().as_bytes())
            .and_then(|()| sync(&staging))
            .and_then(|()| rustix::fs::fsync(&self.directory).map_err(io::Error::from));
        if result.is_err() {
            // Only remove the revision created above. Recovery records survive failed cleanup.
            self.remove_if_present()?;
            return Err(PrivateKeyFile);
        }

        Ok(())
    }

    fn removable_file_exists(&self) -> Result<bool, AssistantError> {
        match self.path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Ok(metadata) if private_file(&metadata) => Ok(true),
            _ => Err(PrivateKeyFile),
        }
    }

    pub(super) fn remove_if_present(&self) -> Result<(), AssistantError> {
        if self.removable_file_exists()? {
            self.remove()?;
        }
        Ok(())
    }

    pub(super) fn for_removal(
        home: Option<&Path>,
        path: Option<&Path>,
        profile: &Profile,
    ) -> Result<Option<Self>, AssistantError> {
        let Some(file) = Self::open_if_present(home, path, profile, false)? else {
            return Ok(None);
        };

        Ok(file.removable_file_exists()?.then_some(file))
    }

    pub(super) fn remove(&self) -> Result<(), AssistantError> {
        fs::remove_file(&self.path).map_err(|_| PrivateKeyFile)
    }
}

fn check_location(home: &Path, library: &Path, directory: &Path) -> Result<(), AssistantError> {
    let metadata = home
        .symlink_metadata()
        .map_err(|_| AssistantError::UnsafeKeyHome)?;
    let canonical_home = home
        .canonicalize()
        .map_err(|_| AssistantError::UnsafeKeyHome)?;
    let writable_by_others = Mode::WGRP | Mode::WOTH;

    if canonical_home != home
        || !metadata.is_dir()
        || metadata.uid() != geteuid().as_raw()
        || Mode::from_raw_mode(metadata.mode() as _).intersects(writable_by_others)
    {
        return Err(AssistantError::UnsafeKeyHome);
    }

    let cwd = std::env::current_dir().map_err(|_| PrivateKeyFile)?;
    let inside_project = cwd.parent().is_some() && home != cwd && directory.starts_with(cwd);
    let library = library.canonicalize().map_err(|_| PrivateKeyFile)?;
    if inside_project || directory.starts_with(library) {
        return Err(AssistantError::KeyInProject);
    }

    for parent in home.ancestors() {
        reject_checkout(parent)?;
    }

    Ok(())
}

fn reject_checkout(directory: &Path) -> Result<(), AssistantError> {
    match directory.join(".git").symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(AssistantError::KeyInProject),
    }
}

fn private(metadata: &fs::Metadata, expected: Mode) -> bool {
    metadata.uid() == geteuid().as_raw() && Mode::from_raw_mode(metadata.mode() as _) == expected
}

fn private_file(metadata: &fs::Metadata) -> bool {
    metadata.is_file() && metadata.nlink() == 1 && private(metadata, FILE_MODE)
}

fn check_file(file: &File) -> Result<(), AssistantError> {
    let metadata = file.metadata().map_err(|_| PrivateKeyFile)?;
    if !private_file(&metadata) {
        return Err(PrivateKeyFile);
    }

    Ok(())
}

// Each record is a validated, non-secret profile. The committed profile decides
// which revision survives a crash on either side of the atomic profile rename.
const RECORD_PREFIX: &str = "provider-private-";

fn record_path(path: &Path, profile: &Profile) -> Result<PathBuf, AssistantError> {
    let revision = profile
        .credential_revision
        .ok_or(AssistantError::ProviderPreferences)?;
    Ok(path.with_file_name(format!("{RECORD_PREFIX}{revision}")))
}

pub(super) fn record_revisions(
    path: &Path,
    previous: Option<&Profile>,
    pending: &Profile,
) -> Result<(), AssistantError> {
    for profile in previous.into_iter().chain([pending]) {
        if profile.key_source != KeySource::PrivateFile {
            continue;
        }

        let record = record_path(path, profile)?;

        // Cleanup already validated the active record under the library lock.
        if Some(profile) == previous
            && record
                .try_exists()
                .map_err(|_| AssistantError::ProviderPreferences)?
        {
            continue;
        }

        profile
            .stage(path)?
            .persist_noclobber(&record)
            .map_err(|_| AssistantError::ProviderPreferences)?;
        super::sync_parent(&record)?;
    }

    Ok(())
}

fn cleanup_records(path: &Path) -> Result<Vec<(PathBuf, Profile)>, AssistantError> {
    let directory = path.parent().ok_or(AssistantError::ProviderPreferences)?;
    let entries = fs::read_dir(directory).map_err(|_| AssistantError::ProviderPreferences)?;
    let mut records = Vec::new();

    for entry in entries {
        let entry = entry.map_err(|_| AssistantError::ProviderPreferences)?;
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(RECORD_PREFIX)
        {
            continue;
        }

        let record = entry.path();
        let metadata = record
            .symlink_metadata()
            .map_err(|_| AssistantError::ProviderPreferences)?;
        if !metadata.is_file() {
            return Err(AssistantError::ProviderPreferences);
        }

        let candidate = Profile::load(&record)?;
        if candidate.key_source != KeySource::PrivateFile
            || record_path(path, &candidate)? != record
        {
            return Err(AssistantError::ProviderPreferences);
        }

        records.push((record, candidate));
    }

    Ok(records)
}

pub(super) fn finish_cleanup(
    home: Option<&Path>,
    path: &Path,
    active: Option<&Profile>,
) -> Result<(), AssistantError> {
    // During repair we cannot tell which key survived. Keep each record until
    // a new profile commits, even if another repair is interrupted first.
    let records = cleanup_records(path)?;
    if !records.is_empty()
        || active.is_some_and(|profile| profile.key_source == KeySource::PrivateFile)
    {
        private_preferences(path)?;
        // The committed profile decides which revision can be retired, including on retry.
        super::sync_parent(path)?;
    }

    // Before a replacement commits, check that the old key can be retired.
    // With unreadable preferences, any recorded revision could be the old key.
    match active {
        Some(profile) if profile.key_source == KeySource::PrivateFile => {
            PrivateKey::for_removal(home, Some(path), profile)?;
        }
        None => {
            for (_, candidate) in &records {
                PrivateKey::for_removal(home, Some(path), candidate)?;
            }
        }
        _ => {}
    }

    let Some(active) = active else {
        return Ok(());
    };

    for (record, candidate) in records {
        // Keep the active reference so logout can retire the key even if
        // provider.json later becomes unreadable. The record contains no secret.
        if active.key_source == KeySource::PrivateFile
            && active.provider == candidate.provider
            && active.credential_revision == candidate.credential_revision
        {
            continue;
        }

        if let Some(retired) = PrivateKey::open_if_present(home, Some(path), &candidate, false)? {
            retired.remove_if_present()?;
            rustix::fs::fsync(&retired.directory).map_err(|_| PrivateKeyFile)?;
        }

        fs::remove_file(record).map_err(|_| AssistantError::ProviderPreferences)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::provider_profile::Provider;
    use std::os::unix::fs::PermissionsExt;
    use uuid::Uuid;

    fn revision() -> Profile {
        let mut profile = Profile::new(Provider::DeepSeek, "deepseek-flash");
        profile.key_source = KeySource::PrivateFile;
        profile.credential_revision = Some(Uuid::new_v4());
        profile
    }

    fn save_key(home: &Path, path: &Path, profile: &Profile) -> PrivateKey {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = PrivateKey::open(Some(home), Some(path), profile, true).unwrap();
        file.write(&"synthetic".into()).unwrap();
        file
    }

    fn private_home(root: &tempfile::TempDir) -> PathBuf {
        let home = root.path().canonicalize().unwrap();
        fs::set_permissions(
            &home,
            fs::Permissions::from_mode(DIRECTORY_MODE.bits() as _),
        )
        .unwrap();
        home
    }

    #[test]
    fn retirement_rejects_a_dangling_directory_symlink() {
        let root = tempfile::tempdir().unwrap();
        let home = private_home(&root);

        let path = root.path().join("library/assistant/provider.json");
        let old = revision();
        let disconnected = Profile::new(Provider::Disconnected, "");
        record_revisions(&path, Some(&old), &disconnected).unwrap();
        std::os::unix::fs::symlink("missing", home.join(".didakt-keys")).unwrap();

        assert_eq!(
            finish_cleanup(Some(&home), &path, Some(&disconnected)),
            Err(PrivateKeyFile)
        );
        assert!(record_path(&path, &old).unwrap().exists());
    }

    #[test]
    fn failed_sync_removes_only_the_new_plaintext_revision() {
        let root = tempfile::tempdir().unwrap();
        let home = private_home(&root);

        let path = root.path().join("library/assistant/provider.json");
        let previous = revision();
        let old = save_key(&home, &path, &previous);
        previous.stage(&path).unwrap().persist(&path).unwrap();

        let replacement = revision();
        let new = PrivateKey::open(Some(&home), Some(&path), &replacement, true).unwrap();
        let fail_sync = |_: &File| Err(io::Error::other("synthetic sync failure"));
        assert_eq!(
            new.write_and_sync(&"replacement".into(), fail_sync),
            Err(PrivateKeyFile)
        );
        assert!(!new.path.try_exists().unwrap());
        assert!(old.read().is_ok());
        assert_eq!(Profile::load(&path).unwrap(), previous);

        // A create collision must never remove an existing key.
        assert!(old.write(&"replacement".into()).is_err());
        assert!(old.read().is_ok());
    }

    #[test]
    fn private_directory_creation_requires_home_sync_on_every_retry() {
        let root = tempfile::tempdir().unwrap();
        let home = private_home(&root);
        let path = home.join("library/assistant/provider.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let pending = revision();
        let directory = home.join(".didakt-keys");

        super::super::FAIL_PARENT_SYNC.set(Some(directory.clone()));
        for _ in 0..2 {
            let opened = PrivateKey::open(Some(&home), Some(&path), &pending, true);
            assert!(matches!(opened, Err(PrivateKeyFile)));
            assert!(directory.read_dir().unwrap().next().is_none());
            assert!(!path.exists());
        }
        super::super::FAIL_PARENT_SYNC.set(None);

        assert!(save_key(&home, &path, &pending).read().is_ok());
    }

    #[test]
    fn failed_profile_directory_sync_preserves_both_revisions_until_retry() {
        let root = tempfile::tempdir().unwrap();
        let home = private_home(&root);
        let path = root.path().join("library/assistant/provider.json");
        let previous = revision();
        let replacement = revision();
        let old = save_key(&home, &path, &previous);
        record_revisions(&path, Some(&previous), &replacement).unwrap();
        let new = save_key(&home, &path, &replacement);
        replacement.stage(&path).unwrap().persist(&path).unwrap();

        super::super::FAIL_PARENT_SYNC.set(Some(path.clone()));
        let cleanup = finish_cleanup(Some(&home), &path, Some(&replacement));
        super::super::FAIL_PARENT_SYNC.set(None);
        assert_eq!(cleanup, Err(AssistantError::ProviderPreferences));
        assert!(old.read().is_ok());
        assert!(new.read().is_ok());
        assert!(record_path(&path, &previous).unwrap().exists());

        finish_cleanup(Some(&home), &path, Some(&replacement)).unwrap();
        assert!(!old.path.exists());
        assert!(new.read().is_ok());
    }

    #[test]
    fn interrupted_cleanup_keeps_the_committed_revision_and_other_libraries() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().canonicalize().unwrap().join("home");
        fs::DirBuilder::new()
            .mode(DIRECTORY_MODE.bits() as _)
            .create(&home)
            .unwrap();

        let path = root.path().join("library/assistant/provider.json");
        let other = root.path().join("other/assistant/provider.json");
        let previous = revision();
        let replacement = revision();
        let disconnected = Profile::new(Provider::Disconnected, "");
        let unrelated = save_key(&home, &other, &previous);

        for committed in [&previous, &replacement, &disconnected] {
            let old = save_key(&home, &path, &previous);
            let logout = committed.provider == Provider::Disconnected;
            let pending = if logout { &disconnected } else { &replacement };
            record_revisions(&path, Some(&previous), pending).unwrap();
            let new = (!logout).then(|| save_key(&home, &path, pending));
            committed.stage(&path).unwrap().persist(&path).unwrap();

            // Reopen after the process died before removing either file.
            let reopened = Profile::load(&path).unwrap();
            finish_cleanup(Some(&home), &path, Some(&reopened)).unwrap();
            assert_eq!(old.path.exists(), committed == &previous);
            if let Some(new) = &new {
                assert_eq!(new.path.exists(), committed == &replacement);
            }
            assert!(unrelated.read().is_ok());

            for candidate in [&previous, &replacement] {
                let record = record_path(&path, candidate).unwrap();
                assert_eq!(record.exists(), candidate == committed);
            }

            if !logout {
                let active = PrivateKey::open(Some(&home), Some(&path), &reopened, false).unwrap();
                assert!(active.read().is_ok());
                active.remove().unwrap();
            }
        }
    }
}
