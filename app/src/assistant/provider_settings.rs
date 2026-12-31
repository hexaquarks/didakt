use std::fs::{self, File, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use secrecy::{ExposeSecret, SecretSlice, SecretString};

use super::AnswerProgress;
use super::commands::Command;
use super::prompt::AssistantPrompt;
use super::provider::{Answer, AssistantError, Codex};
use super::provider_api::ApiProviders;
use super::provider_profile::{
    KeySource, Keychain, Profile, Provider, SecretStore, resolve_key, validate_key,
};

#[cfg(unix)]
#[path = "private_key.rs"]
mod private_key;
#[cfg(unix)]
use private_key::PrivateKey;

#[derive(Clone)]
pub(super) struct ProviderBackends {
    pub(super) codex: Codex,
    pub(super) api: ApiProviders,
    pub(super) opencode: Option<PathBuf>,
    pub(super) store: Arc<dyn SecretStore>,
    pub(super) private_home: Option<PathBuf>,
    pub(super) environment: fn(&str) -> Option<String>,
}

impl Default for ProviderBackends {
    fn default() -> Self {
        Self {
            codex: Codex::default(),
            api: ApiProviders::default(),
            opencode: super::opencode::registration_path(),
            store: Arc::new(Keychain::new(None)),
            private_home: if cfg!(target_os = "linux") {
                std::env::home_dir()
            } else {
                None
            },
            environment: |name| std::env::var(name).ok(),
        }
    }
}

impl ProviderBackends {
    pub(super) async fn answer(
        &self,
        profile: Profile,
        prompt: &AssistantPrompt,
        path: Option<PathBuf>,
        progress: AnswerProgress,
    ) -> Result<Answer, AssistantError> {
        let path = path.as_deref();
        check_profile(path, &profile)?;
        let admit_request = || lock_current_profile(path, &profile);

        match profile.provider {
            Provider::Codex => {
                self.codex
                    .clone()
                    .with_model(profile.model.clone())
                    .request(prompt, Some(&progress), admit_request)
                    .await
            }
            Provider::OpenAi | Provider::Anthropic | Provider::Gemini | Provider::DeepSeek => {
                let key = self.request_key(&profile, path).await?;

                self.api
                    .answer(&profile, &key, prompt, progress, admit_request)
                    .await
            }
            Provider::Copilot => {
                super::copilot::answer(
                    profile.copilot_account()?,
                    &profile.model,
                    prompt,
                    progress,
                    admit_request,
                )
                .await
            }
            Provider::Ollama => {
                super::ollama::answer(&profile.model, prompt, progress, admit_request).await
            }
            Provider::OpenCode => {
                let registration = self.opencode.as_deref();
                super::opencode::answer(registration, &profile.model, prompt, admit_request).await
            }
            Provider::Disconnected => Err(AssistantError::ProviderDisconnected),
        }
    }

    pub(super) async fn active_models(
        &self,
        profile: Profile,
        path: Option<PathBuf>,
    ) -> Result<Vec<String>, AssistantError> {
        let path = path.as_deref();
        check_profile(path, &profile)?;

        if profile.provider == Provider::Copilot {
            let expected = profile.copilot_account()?;
            let (account, models) =
                super::copilot::discover(Some(expected), || lock_current_profile(path, &profile))
                    .await?;

            if account != expected {
                return Err(AssistantError::CopilotLogin);
            }

            return Ok(models);
        }

        if profile.provider == Provider::Ollama {
            return super::ollama::discover(|| lock_current_profile(path, &profile)).await;
        }

        if profile.provider == Provider::OpenCode {
            return super::opencode::discover(self.opencode.as_deref(), || {
                lock_current_profile(path, &profile)
            })
            .await;
        }

        let key = self.request_key(&profile, path).await?;

        self.api
            .models(profile.provider, &key, || {
                lock_current_profile(path, &profile)
            })
            .await
    }

    async fn request_key(
        &self,
        profile: &Profile,
        path: Option<&Path>,
    ) -> Result<SecretString, AssistantError> {
        let backends = self.clone();
        let expected = profile.clone();
        let path = path.map(Path::to_owned);

        tokio::task::spawn_blocking(move || {
            // Read preferences and the associated key together. Another window can replace both.
            let path = path.as_deref();
            let lock = lock_current_profile(path, &expected)?;
            let key = backends.read_key(&expected, path);

            // A child process can inherit the descriptor until exec. Release the lock
            // before request admission tries to acquire it again.
            if let Some(lock) = lock {
                lock.unlock()
                    .map_err(|_| AssistantError::ProviderPreferences)?;
            }

            key
        })
        .await
        .map_err(|_| AssistantError::CredentialStore)?
    }

    fn read_key(
        &self,
        profile: &Profile,
        path: Option<&Path>,
    ) -> Result<SecretString, AssistantError> {
        if profile.key_source == KeySource::PrivateFile {
            #[cfg(unix)]
            return PrivateKey::open(self.private_home.as_deref(), path, profile, false)?.read();
            #[cfg(not(unix))]
            return Err(AssistantError::PrivateKeyFile);
        }

        resolve_key(profile.provider, self.store.as_ref(), self.environment)
    }
}

pub(super) fn admit_login(
    path: Option<&Path>,
    previous: &Result<Profile, AssistantError>,
) -> Result<Option<File>, AssistantError> {
    let lock = lock_unchanged_profile(path, previous)?;
    check_logout(path)?;
    Ok(lock)
}

fn check_logout(path: Option<&Path>) -> Result<(), AssistantError> {
    if let Some(path) = path
        && marker_pending(&logout_path(path))?
    {
        return Err(AssistantError::InterruptedLogout);
    }

    Ok(())
}

fn lock_unchanged_profile(
    path: Option<&Path>,
    previous: &Result<Profile, AssistantError>,
) -> Result<Option<File>, AssistantError> {
    let lock = path.map(lock_profile).transpose()?;

    // A new login can repair unreadable preferences, but must not race another login.
    if let Some(path) = path
        && Profile::load(path) != *previous
    {
        return Err(AssistantError::ProviderPreferencesChanged);
    }

    Ok(lock)
}

fn lock_current_profile(
    path: Option<&Path>,
    expected: &Profile,
) -> Result<Option<File>, AssistantError> {
    let lock = path.map(lock_profile).transpose()?;
    check_profile(path, expected)?;
    check_logout(path)?;
    if expected.provider.key_variable().is_some()
        && let Some(path) = path
        && marker_pending(&key_update_path(path))?
    {
        return Err(AssistantError::InterruptedKeyUpdate);
    }

    Ok(lock)
}

pub(super) fn check_profile(path: Option<&Path>, expected: &Profile) -> Result<(), AssistantError> {
    if let Some(path) = path
        && Profile::load(path).as_ref() != Ok(expected)
    {
        return Err(AssistantError::ProviderPreferencesChanged);
    }

    Ok(())
}

pub(super) struct ProviderSettings {
    pub(super) profile: Result<Profile, AssistantError>,
    pub(super) path: Option<PathBuf>,
    pub(super) backends: ProviderBackends,
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self {
            profile: Ok(Profile::default()),
            path: None,
            backends: ProviderBackends::default(),
        }
    }
}

impl ProviderSettings {
    pub(super) fn load(path: PathBuf) -> Self {
        let backends = ProviderBackends {
            store: Arc::new(Keychain::new(Some(&path))),
            ..ProviderBackends::default()
        };

        Self {
            profile: Profile::load(&path),
            path: Some(path),
            backends,
        }
    }

    pub(super) fn refresh(&mut self) -> bool {
        let Some(path) = &self.path else {
            return false;
        };
        let latest = Profile::load(path);
        let changed = latest != self.profile;
        self.profile = latest;

        changed
    }

    pub(super) fn is_current(&self) -> bool {
        self.path
            .as_ref()
            .is_none_or(|path| Profile::load(path) == self.profile)
    }
}

struct ProfileWriteLock(File);

impl Drop for ProfileWriteLock {
    fn drop(&mut self) {
        // A child starting during a save can retain the descriptor until exec.
        let _ = self.0.unlock();
    }
}

pub(super) fn save_connection(
    path: Option<&Path>,
    previous: Result<Profile, AssistantError>,
    profile: &Profile,
    new_key: Option<&SecretString>,
    command: Command,
    backends: &ProviderBackends,
) -> Result<Option<AssistantError>, AssistantError> {
    let _lock = lock_unchanged_profile(path, &previous)?.map(ProfileWriteLock);
    if command != Command::Logout {
        check_logout(path)?;
    }

    let (marker, recovery_error) = if command == Command::Logout {
        (path.map(logout_path), AssistantError::InterruptedLogout)
    } else {
        (
            path.map(key_update_path),
            AssistantError::InterruptedKeyUpdate,
        )
    };
    let interrupted = marker
        .as_deref()
        .map(marker_pending)
        .transpose()?
        .unwrap_or(false);
    if command == Command::Model && interrupted {
        return Err(AssistantError::InterruptedKeyUpdate);
    }

    let old = previous.as_ref().ok();
    if command == Command::Logout
        && interrupted
        && let Some(path) = path
    {
        verify_logout_target(path, old, backends.store.as_ref())?;
    }

    #[cfg(unix)]
    if command != Command::Model
        && let Some(path) = path
    {
        // A missing file loads as the default profile. It cannot prove that
        // the previous key was retired before this login reaches consent.
        let saved = path
            .try_exists()
            .map_err(|_| AssistantError::ProviderPreferences)?;
        let committed = if saved { old } else { None };
        private_key::finish_cleanup(backends.private_home.as_deref(), path, committed)?;
    }

    let new_key = new_key.filter(|_| command == Command::Login);
    let update = match (command, old) {
        (Command::Logout, Some(active)) if active.provider.key_variable().is_some() => {
            if active.key_source == KeySource::PrivateFile {
                return disconnect_private_key(path, active, profile, backends);
            }

            // Keep the provider visible behind the update marker until deletion succeeds.
            // After an interruption, /logout can retry without guessing which key to remove.
            KeyUpdate::prepare(path, active, None, backends)?
        }
        (Command::Login, _) if new_key.is_some() => {
            KeyUpdate::prepare(path, profile, new_key, backends)?
        }
        _ => None,
    };

    // A directory that allows creation may still deny the open needed for
    // fsync. Check before a new marker can disable the existing connection.
    #[cfg(unix)]
    if update.is_some()
        && let Some(path) = path
    {
        sync_library_directories(path)?;
    }

    let staged = path.map(|path| profile.stage(path)).transpose()?;

    #[cfg(unix)]
    if command == Command::Login
        && let Some(path) = path
    {
        private_key::record_revisions(path, old, profile)?;
    }

    if let Some(change) = &update {
        // A crash between writes must never authorize a request with the wrong key.
        if !interrupted && let Some(marker) = &marker {
            let account = match (command, change) {
                (Command::Logout, KeyUpdate::Native { provider, .. }) => {
                    Keychain::new(path).account(*provider)?
                }
                _ => String::new(),
            };
            begin_marker(marker, account.as_bytes(), File::sync_all)?;
        }

        if let Some(marker) = &marker {
            sync_parent(marker).map_err(|_| recovery_error)?;
        }

        if let Err(error) = change.apply(new_key) {
            change
                .recover_failed_write(new_key)
                .map_err(|_| recovery_error)?;
            if !interrupted && let Some(marker) = &marker {
                clear_marker(marker).map_err(|_| recovery_error)?;
            }
            return Err(error);
        }
    }

    if let Some((file, path)) = staged.zip(path)
        && file.persist(path).is_err()
    {
        if let Some(change) = update {
            change
                .rollback_committed_key(new_key)
                .map_err(|_| recovery_error)?;
            if !interrupted && let Some(marker) = &marker {
                clear_marker(marker).map_err(|_| recovery_error)?;
            }
        }

        return Err(AssistantError::ProviderPreferences);
    }

    if !matches!(command, Command::Login | Command::Logout) {
        return Ok(None);
    }

    let Err(error) = finish_key_update(path, profile, backends) else {
        return Ok(None);
    };

    // Retirement depends on safe file metadata, even when the old bytes are malformed.
    #[cfg(unix)]
    if error == AssistantError::PrivateKeyFile
        && let (Some(path), Some(active)) = (path, old)
        && active.key_source == KeySource::PrivateFile
        && PrivateKey::for_removal(backends.private_home.as_deref(), Some(path), active)?.is_some()
    {
        let rollback = active.stage(path)?;
        // File revisions are retired by cleanup only after the restored profile is durable.
        if let Some(change @ KeyUpdate::Native { .. }) = update {
            change.rollback_committed_key(new_key)?;
        }

        rollback
            .persist(path)
            .map_err(|_| AssistantError::InterruptedKeyUpdate)?;

        // A failed repair must preserve the marker from the original interruption.
        private_key::finish_cleanup(backends.private_home.as_deref(), path, Some(active))?;
        if !interrupted {
            clear_marker(&key_update_path(path))?;
        }

        return Err(error);
    }

    Ok(Some(error))
}

fn finish_key_update(
    path: Option<&Path>,
    profile: &Profile,
    backends: &ProviderBackends,
) -> Result<(), AssistantError> {
    if let Some(path) = path {
        #[cfg(unix)]
        private_key::finish_cleanup(backends.private_home.as_deref(), path, Some(profile))?;
        if marker_pending(&key_update_path(path))? || marker_pending(&logout_path(path))? {
            sync_parent(path)?;
        }
        clear_marker(&key_update_path(path))?;
        clear_marker(&logout_path(path)).map_err(|_| AssistantError::InterruptedLogout)?;
    }

    Ok(())
}

fn disconnect_private_key(
    path: Option<&Path>,
    active: &Profile,
    disconnected: &Profile,
    backends: &ProviderBackends,
) -> Result<Option<AssistantError>, AssistantError> {
    let change = KeyUpdate::prepare(path, active, None, backends)?;
    let rollback = path.map(|path| active.stage(path)).transpose()?;

    // A crash during deletion must leave requests disabled, even if the key is already gone.
    if let Some(path) = path {
        #[cfg(unix)]
        private_key::record_revisions(path, Some(active), disconnected)?;
        disconnected
            .stage(path)?
            .persist(path)
            .map_err(|_| AssistantError::ProviderPreferences)?;
        if let Err(error) = sync_parent(path) {
            return Ok(Some(error));
        }
    }

    if let Some(change) = change
        && let Err(error) = change.apply(None)
    {
        change.recover_failed_write(None)?;
        if let Some((file, path)) = rollback.zip(path) {
            file.persist(path)
                .map_err(|_| AssistantError::InterruptedKeyUpdate)?;
        }

        return Err(error);
    }

    Ok(finish_key_update(path, disconnected, backends).err())
}

enum KeyUpdate<'a> {
    Native {
        store: &'a dyn SecretStore,
        provider: Provider,
        previous: Option<SecretSlice<u8>>,
    },
    #[cfg(unix)]
    File(PrivateKey),
}

impl<'a> KeyUpdate<'a> {
    // Only logout can have nothing to do, when the private file is already gone.
    fn prepare(
        path: Option<&Path>,
        profile: &Profile,
        key: Option<&SecretString>,
        backends: &'a ProviderBackends,
    ) -> Result<Option<Self>, AssistantError> {
        if let Some(candidate) = key {
            validate_key(candidate)?;
        }

        let store = backends.store.as_ref();
        let provider = profile.provider;
        if profile.key_source == KeySource::PrivateFile {
            #[cfg(not(unix))]
            return Err(AssistantError::PrivateKeyFile);
            #[cfg(unix)]
            {
                let home = backends.private_home.as_deref();
                if key.is_none() {
                    let Some(file) = PrivateKey::for_removal(home, path, profile)? else {
                        return Ok(None);
                    };

                    return Ok(Some(Self::File(file)));
                }

                // Consent applies only while the service is still confirmed absent.
                match store.get_for_login(provider) {
                    Err(AssistantError::NoSecretService) => {}
                    Err(error) => return Err(error),
                    Ok(_) => return Err(AssistantError::ServiceRestored),
                }

                let file = PrivateKey::open(home, path, profile, true)?;
                return Ok(Some(Self::File(file)));
            }
        }

        // A readable value may be malformed. Keep it verbatim for rollback only.
        let previous = store.get_for_login(provider)?;

        Ok(Some(Self::Native {
            store,
            provider,
            previous,
        }))
    }

    fn apply(&self, key: Option<&SecretString>) -> Result<(), AssistantError> {
        match self {
            Self::Native {
                store, provider, ..
            } => {
                let bytes = key.map(|value| value.expose_secret().as_bytes());
                write_native(*store, *provider, bytes)
            }
            #[cfg(unix)]
            Self::File(file) => match key {
                Some(key) => file.write(key),
                None => file.remove_if_present(),
            },
        }
    }

    fn recover_failed_write(&self, attempted: Option<&SecretString>) -> Result<(), AssistantError> {
        match self {
            Self::Native {
                store,
                provider,
                previous,
            } => {
                // A store may report failure after accepting a write. Only undo our own value.
                let saved = store
                    .get_for_login(*provider)
                    .map_err(|_| AssistantError::InterruptedKeyUpdate)?;
                let current = saved.as_ref().map(ExposeSecret::expose_secret);
                if current == previous.as_ref().map(ExposeSecret::expose_secret) {
                    return Ok(());
                }
                if current != attempted.map(|key| key.expose_secret().as_bytes()) {
                    return Err(AssistantError::InterruptedKeyUpdate);
                }

                write_native(
                    *store,
                    *provider,
                    previous.as_ref().map(ExposeSecret::expose_secret),
                )
                .map_err(|_| AssistantError::InterruptedKeyUpdate)
            }
            // File writes discard failed revisions directly. Failed deletion leaves the old profile intact.
            #[cfg(unix)]
            Self::File(_) => Ok(()),
        }
    }

    fn rollback_committed_key(
        &self,
        attempted: Option<&SecretString>,
    ) -> Result<(), AssistantError> {
        match self {
            // Other native clients do not share our profile lock. Recheck before undoing the write.
            Self::Native { .. } => self.recover_failed_write(attempted),
            #[cfg(unix)]
            Self::File(file) => file
                .remove()
                .map_err(|_| AssistantError::InterruptedKeyUpdate),
        }
    }
}

fn write_native(
    store: &dyn SecretStore,
    provider: Provider,
    value: Option<&[u8]>,
) -> Result<(), AssistantError> {
    match value {
        Some(bytes) => store.set(provider, bytes)?,
        None => store.delete(provider)?,
    }

    let saved = store
        .get_for_login(provider)
        .map_err(|_| AssistantError::CredentialStore)?;
    if saved.as_ref().map(ExposeSecret::expose_secret) != value {
        return Err(AssistantError::CredentialStore);
    }

    Ok(())
}

fn key_update_path(profile: &Path) -> PathBuf {
    profile.with_file_name("provider-key-update")
}

fn logout_path(profile: &Path) -> PathBuf {
    profile.with_file_name("provider-key-logout")
}

// Aliases share the marker but not the path-derived native account.
fn verify_logout_target(
    path: &Path,
    active: Option<&Profile>,
    store: &dyn SecretStore,
) -> Result<(), AssistantError> {
    let (target, account) = read_logout_record(path)?;
    let active = active.ok_or(AssistantError::LogoutTargetChanged)?;
    if Keychain::new(Some(path)).account(target)? != account {
        return Err(AssistantError::LogoutTargetChanged);
    }

    if active.provider == target && active.key_source != KeySource::PrivateFile {
        return Ok(());
    }

    // A crash after committing disconnection can leave just the marker.
    if active.provider == Provider::Disconnected && store.get_for_login(target)?.is_none() {
        return Ok(());
    }

    Err(AssistantError::LogoutTargetChanged)
}

fn read_logout_record(path: &Path) -> Result<(Provider, String), AssistantError> {
    let mut options = File::options();
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;

        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }

    let marker = options
        .read(true)
        .open(logout_path(path))
        .map_err(|_| AssistantError::InvalidLogoutRecord)?;
    if !marker.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(AssistantError::InvalidLogoutRecord);
    }

    let mut account = String::new();
    marker
        .take(128)
        .read_to_string(&mut account)
        .map_err(|_| AssistantError::InvalidLogoutRecord)?;

    let (variable, namespace) = account
        .split_once(':')
        .ok_or(AssistantError::InvalidLogoutRecord)?;
    if namespace.len() != 64 || !namespace.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(AssistantError::InvalidLogoutRecord);
    }

    let providers = [
        Provider::OpenAi,
        Provider::Anthropic,
        Provider::Gemini,
        Provider::DeepSeek,
    ];
    let target = providers
        .into_iter()
        .find(|provider| provider.key_variable() == Some(variable))
        .ok_or(AssistantError::InvalidLogoutRecord)?;

    Ok((target, account))
}

#[cfg(unix)]
fn sync_library_directories(path: &Path) -> Result<(), AssistantError> {
    use rustix::fs::{Access, access};

    // Earlier attempts may have created several nested directories. Stop at
    // a parent where we cannot create children, including search-only paths.
    let mut entry = path.parent().ok_or(AssistantError::LibrarySync)?;
    while let Some(parent) = entry.parent() {
        match access(parent.join("."), Access::WRITE_OK) {
            Ok(()) => sync_parent(entry).map_err(|_| AssistantError::LibrarySync)?,
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::ROFS) => break,
            Err(_) => return Err(AssistantError::LibrarySync),
        }
        entry = parent;
    }

    Ok(())
}

#[cfg(test)]
thread_local! {
    pub(super) static FAIL_PARENT_SYNC: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

// File sync alone does not commit a rename or unlink in the containing directory.
fn sync_parent(path: &Path) -> Result<(), AssistantError> {
    #[cfg(test)]
    if FAIL_PARENT_SYNC.with_borrow(|failure| failure.as_deref() == Some(path)) {
        return Err(AssistantError::ProviderPreferences);
    }

    let directory = path.parent().ok_or(AssistantError::ProviderPreferences)?;
    #[cfg(unix)]
    {
        let handle =
            File::open(directory.join(".")).map_err(|_| AssistantError::ProviderPreferences)?;
        rustix::fs::fsync(handle).map_err(|_| AssistantError::ProviderPreferences)?;
    }

    Ok(())
}

fn begin_marker(
    path: &Path,
    contents: &[u8],
    sync: impl FnOnce(&File) -> std::io::Result<()>,
) -> Result<(), AssistantError> {
    let directory = path.parent().ok_or(AssistantError::ProviderPreferences)?;
    let mut marker = tempfile::NamedTempFile::new_in(directory)
        .map_err(|_| AssistantError::ProviderPreferences)?;
    marker
        .write_all(contents)
        .map_err(|_| AssistantError::ProviderPreferences)?;
    sync(marker.as_file()).map_err(|_| AssistantError::ProviderPreferences)?;
    marker
        .persist_noclobber(path)
        .map_err(|_| AssistantError::ProviderPreferences)?;

    Ok(())
}

fn marker_pending(path: &Path) -> Result<bool, AssistantError> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(AssistantError::ProviderPreferences),
    }
}

fn clear_marker(path: &Path) -> Result<(), AssistantError> {
    match fs::remove_file(path) {
        Ok(()) => sync_parent(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AssistantError::InterruptedKeyUpdate),
    }
}

fn lock_profile(path: &Path) -> Result<File, AssistantError> {
    let directory = path.parent().ok_or(AssistantError::ProviderPreferences)?;
    fs::create_dir_all(directory).map_err(|_| AssistantError::ProviderPreferences)?;
    let mut options = File::options();
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;

        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }

    let lock = options
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("provider.lock"))
        .map_err(|_| AssistantError::ProviderPreferences)?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(AssistantError::ProviderPreferencesBusy),
        Err(TryLockError::Error(_)) => Err(AssistantError::ProviderPreferences),
    }
}

#[cfg(unix)]
#[test]
fn profile_write_lock_releases_with_an_inherited_descriptor_open() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let lock = ProfileWriteLock(lock_profile(&path).unwrap());
    let inherited = lock.0.try_clone().unwrap();

    assert!(matches!(
        lock_profile(&path),
        Err(AssistantError::ProviderPreferencesBusy)
    ));

    drop(lock);
    let _next = lock_profile(&path).unwrap();
    drop(inherited);
}

#[test]
fn failed_marker_sync_preserves_request_admission_and_existing_markers() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let active = Profile::new(Provider::DeepSeek, "deepseek-flash");
    active.stage(&path).unwrap().persist(&path).unwrap();

    let marker = key_update_path(&path);
    let fail_sync = |_: &File| Err(std::io::Error::other("synthetic sync failure"));
    assert!(begin_marker(&marker, b"", fail_sync).is_err());
    assert!(!marker_pending(&marker).unwrap());
    assert!(lock_current_profile(Some(&path), &active).is_ok());

    begin_marker(&marker, b"", File::sync_all).unwrap();
    assert!(begin_marker(&marker, b"", fail_sync).is_err());
    assert!(marker_pending(&marker).unwrap());
}

#[test]
fn failed_marker_directory_sync_stops_native_mutation_even_on_retry() {
    struct ReadOnlyStore;

    impl SecretStore for ReadOnlyStore {
        fn get(&self, _: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
            Ok(Some(b"prior".to_vec().into()))
        }

        fn set(&self, _: Provider, _: &[u8]) -> Result<(), AssistantError> {
            panic!("replacement before a durable marker")
        }

        fn delete(&self, _: Provider) -> Result<(), AssistantError> {
            panic!("deletion before a durable marker")
        }
    }

    let backends = ProviderBackends {
        store: Arc::new(ReadOnlyStore),
        private_home: None,
        environment: |_| None,
        ..ProviderBackends::default()
    };

    for command in [Command::Login, Command::Logout] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("provider.json");
        let active = Profile::new(Provider::DeepSeek, "deepseek-flash");
        active.stage(&path).unwrap().persist(&path).unwrap();

        let marker = if command == Command::Login {
            key_update_path(&path)
        } else {
            logout_path(&path)
        };
        // Fail before publication, after publication, then on a retry with
        // the original marker still in place.
        for (failure, blocked) in [
            (root.path(), false),
            (marker.as_path(), true),
            (root.path(), true),
        ] {
            FAIL_PARENT_SYNC.set(Some(failure.to_owned()));
            for _ in 0..2 {
                let result = save_connection(
                    Some(&path),
                    Ok(active.clone()),
                    &active,
                    Some(&"replacement".into()),
                    command,
                    &backends,
                );
                assert!(result.is_err());
                assert_eq!(marker_pending(&marker).unwrap(), blocked);
                assert_eq!(Profile::load(&path).unwrap(), active);
                assert_eq!(lock_current_profile(Some(&path), &active).is_err(), blocked);
            }
            FAIL_PARENT_SYNC.set(None);
        }
    }
}

#[test]
fn malformed_logout_records_require_restoring_the_record() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("provider.json");
    for value in [b"".as_slice(), b"bad:record", b"\xff"] {
        fs::write(logout_path(&path), value).unwrap();
        assert_eq!(
            read_logout_record(&path),
            Err(AssistantError::InvalidLogoutRecord)
        );
        assert!(check_logout(Some(&path)).is_err());
    }
}
