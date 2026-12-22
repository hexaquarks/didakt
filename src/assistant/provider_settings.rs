use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use secrecy::{ExposeSecret, SecretString};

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
    pub(super) store: Arc<dyn SecretStore>,
    pub(super) private_home: Option<PathBuf>,
    pub(super) environment: fn(&str) -> Option<String>,
}

impl Default for ProviderBackends {
    fn default() -> Self {
        Self {
            codex: Codex::default(),
            api: ApiProviders::default(),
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
    if expected.provider.key_variable().is_some()
        && path.map(key_update_pending).transpose()?.unwrap_or(false)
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

pub(super) fn save_connection(
    path: Option<&Path>,
    previous: Result<Profile, AssistantError>,
    profile: &Profile,
    new_key: Option<&SecretString>,
    command: Command,
    backends: &ProviderBackends,
) -> Result<Option<AssistantError>, AssistantError> {
    let _lock = admit_login(path, &previous)?;
    let interrupted = path.map(key_update_pending).transpose()?.unwrap_or(false);
    if command == Command::Model && interrupted {
        return Err(AssistantError::InterruptedKeyUpdate);
    }

    let staged = path.map(|path| profile.stage(path)).transpose()?;
    let old = previous.as_ref().ok();
    let update = match (command, new_key, old) {
        (Command::Login, Some(key), _) => {
            Some(KeyUpdate::prepare(path, profile, Some(key), backends)?)
        }
        (Command::Logout, _, Some(active)) if active.provider.key_variable().is_some() => {
            Some(KeyUpdate::prepare(path, active, None, backends)?)
        }
        _ => None,
    };

    if let Some(change) = &update {
        // A crash between writes must never authorize a request with the wrong key.
        if !interrupted && let Some(path) = path {
            File::create_new(key_update_path(path))
                .and_then(|marker| marker.sync_all())
                .map_err(|_| AssistantError::ProviderPreferences)?;
        }

        if let Err(error) = change.apply(new_key) {
            change.recover_failed_write(new_key)?;
            if !interrupted && let Some(path) = path {
                clear_key_update(path)?;
            }
            return Err(error);
        }
    }

    if let Some((file, path)) = staged.zip(path)
        && file.persist(path).is_err()
    {
        if let Some(change) = update {
            change.restore()?;
            if !interrupted {
                clear_key_update(path)?;
            }
        }

        return Err(AssistantError::ProviderPreferences);
    }

    let mut warning = None;
    if command == Command::Login || update.is_some() {
        warning = path.and_then(|path| clear_key_update(path).err());
    }

    #[cfg(unix)]
    if command == Command::Login
        && let Some(old) = old
        && old.key_source == KeySource::PrivateFile
    {
        let cleanup = PrivateKey::open(backends.private_home.as_deref(), path, old, false)
            .and_then(|file| file.remove());
        warning = warning.or(cleanup.err());
    }

    Ok(warning)
}

enum KeyUpdate<'a> {
    Native {
        store: &'a dyn SecretStore,
        provider: Provider,
        previous: Option<SecretString>,
    },
    #[cfg(unix)]
    File {
        file: PrivateKey,
        previous: Option<SecretString>,
    },
}

impl<'a> KeyUpdate<'a> {
    fn prepare(
        path: Option<&Path>,
        profile: &Profile,
        key: Option<&SecretString>,
        backends: &'a ProviderBackends,
    ) -> Result<Self, AssistantError> {
        let store = backends.store.as_ref();
        let provider = profile.provider;
        if profile.key_source == KeySource::PrivateFile {
            #[cfg(not(unix))]
            return Err(AssistantError::PrivateKeyFile);
            #[cfg(unix)]
            {
                // Consent applies only while the service is still confirmed absent.
                if key.is_some() {
                    match store.get_for_login(provider) {
                        Err(AssistantError::NoSecretService) => {}
                        Err(error) => return Err(error),
                        Ok(_) => return Err(AssistantError::ServiceRestored),
                    }
                }

                let file = PrivateKey::open(
                    backends.private_home.as_deref(),
                    path,
                    profile,
                    key.is_some(),
                )?;
                let previous = if key.is_none() {
                    Some(file.read()?)
                } else {
                    None
                };
                return Ok(Self::File { file, previous });
            }
        }

        let previous = store.get_for_login(provider)?;
        if let Some(saved) = &previous {
            validate_key(saved).map_err(|_| AssistantError::CredentialStore)?;
        }
        Ok(Self::Native {
            store,
            provider,
            previous,
        })
    }

    fn apply(&self, key: Option<&SecretString>) -> Result<(), AssistantError> {
        match self {
            Self::Native {
                store, provider, ..
            } => {
                match key {
                    Some(key) => store.set(*provider, key)?,
                    None => store.delete(*provider)?,
                }
                let saved = store
                    .get_for_login(*provider)
                    .map_err(|_| AssistantError::CredentialStore)?;
                if saved.as_ref().map(ExposeSecret::expose_secret)
                    != key.map(ExposeSecret::expose_secret)
                {
                    return Err(AssistantError::CredentialStore);
                }
                Ok(())
            }
            #[cfg(unix)]
            Self::File { file, .. } => match key {
                Some(key) => file.write(key),
                None => file.remove(),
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
                if current != attempted.map(ExposeSecret::expose_secret) {
                    return Err(AssistantError::InterruptedKeyUpdate);
                }

                self.restore()
            }
            // File operations commit in a single rename or unlink.
            #[cfg(unix)]
            Self::File { .. } => Ok(()),
        }
    }

    fn restore(&self) -> Result<(), AssistantError> {
        match self {
            Self::Native { previous, .. } => self.apply(previous.as_ref()),
            #[cfg(unix)]
            Self::File { previous, .. } => self.apply(previous.as_ref()),
        }
        .map_err(|_| AssistantError::InterruptedKeyUpdate)
    }
}

fn key_update_path(profile: &Path) -> PathBuf {
    profile.with_file_name("provider-key-update")
}

fn key_update_pending(profile: &Path) -> Result<bool, AssistantError> {
    match key_update_path(profile).symlink_metadata() {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(AssistantError::ProviderPreferences),
    }
}

fn clear_key_update(profile: &Path) -> Result<(), AssistantError> {
    match fs::remove_file(key_update_path(profile)) {
        Ok(()) => Ok(()),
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
