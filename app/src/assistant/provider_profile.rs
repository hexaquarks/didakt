use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use secrecy::{ExposeSecret, SecretSlice, SecretString};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use uuid::Uuid;

use super::provider::{AssistantError, DEFAULT_CODEX_MODEL};

const MAX_PROFILE_BYTES: u64 = 16 * 1024;
pub(super) const MAX_MODEL_BYTES: usize = 100;
pub(super) const MAX_API_KEY_BYTES: usize = 4096;
const KEYCHAIN_SERVICE: &str = "didakt.llm";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Codex,
    OpenAi,
    Anthropic,
    Ollama,
    Gemini,
    DeepSeek,
    Copilot,
    OpenCode,
    Disconnected,
}

impl Provider {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Codex => "ChatGPT / Codex",
            Self::OpenAi => "OpenAI API",
            Self::Anthropic => "Anthropic API",
            Self::Gemini => "Gemini API",
            Self::DeepSeek => "DeepSeek API",
            Self::Copilot => "GitHub Copilot",
            Self::Ollama => "Ollama (local)",
            Self::OpenCode => "OpenCode",
            Self::Disconnected => "Not connected",
        }
    }

    pub(super) fn key_variable(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("OPENAI_API_KEY"),
            Self::Gemini => Some("GEMINI_API_KEY"),
            Self::DeepSeek => Some("DEEPSEEK_API_KEY"),
            Self::Anthropic => Some("ANTHROPIC_API_KEY"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum KeySource {
    Saved,
    Environment,
    PrivateFile,
    Copilot(String),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub(super) provider: Provider,
    pub(super) model: String,
    pub(super) key_source: KeySource,
    // Each login invalidates older windows, even when the provider and model match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) credential_revision: Option<Uuid>,
}

impl Default for Profile {
    fn default() -> Self {
        Self::new(Provider::Codex, DEFAULT_CODEX_MODEL)
    }
}

impl Profile {
    pub(super) fn new(provider: Provider, model: &str) -> Self {
        Self {
            provider,
            model: model.into(),
            key_source: KeySource::Saved,
            credential_revision: None,
        }
    }

    pub(super) fn load(path: &Path) -> Result<Self, AssistantError> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(_) => return Err(AssistantError::ProviderPreferences),
        };
        let mut bytes = Vec::new();
        file.take(MAX_PROFILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| AssistantError::ProviderPreferences)?;

        if bytes.len() as u64 > MAX_PROFILE_BYTES {
            return Err(AssistantError::ProviderPreferences);
        }
        let profile: Self =
            serde_json::from_slice(&bytes).map_err(|_| AssistantError::ProviderPreferences)?;
        if !profile.valid() {
            return Err(AssistantError::ProviderPreferences);
        }

        Ok(profile)
    }

    pub(super) fn stage(&self, path: &Path) -> Result<NamedTempFile, AssistantError> {
        if !self.valid() {
            return Err(AssistantError::ProviderPreferences);
        }

        let directory = path.parent().ok_or(AssistantError::ProviderPreferences)?;
        fs::create_dir_all(directory).map_err(|_| AssistantError::ProviderPreferences)?;
        let mut staging =
            NamedTempFile::new_in(directory).map_err(|_| AssistantError::ProviderPreferences)?;

        serde_json::to_writer(&mut staging, self)
            .map_err(|_| AssistantError::ProviderPreferences)?;
        staging
            .flush()
            .map_err(|_| AssistantError::ProviderPreferences)?;
        staging
            .as_file()
            .sync_all()
            .map_err(|_| AssistantError::ProviderPreferences)?;

        Ok(staging)
    }

    pub(super) fn copilot_account(&self) -> Result<&str, AssistantError> {
        let KeySource::Copilot(account) = &self.key_source else {
            return Err(AssistantError::CopilotLogin);
        };

        if self.provider != Provider::Copilot
            || self.credential_revision.is_none()
            || !super::copilot::valid_account(account)
        {
            return Err(AssistantError::CopilotLogin);
        }

        if !super::copilot::valid_model(&self.model) {
            return Err(AssistantError::CopilotAccess);
        }

        Ok(account)
    }

    fn valid(&self) -> bool {
        if self.key_source == KeySource::PrivateFile
            && (self.provider.key_variable().is_none() || self.credential_revision.is_none())
        {
            return false;
        }

        if self.provider == Provider::Copilot || matches!(self.key_source, KeySource::Copilot(_)) {
            return self.copilot_account().is_ok();
        }

        if self.provider == Provider::Disconnected {
            return self.model.is_empty();
        }

        if self.provider == Provider::Ollama {
            return super::ollama::valid_model(&self.model);
        }

        if self.provider == Provider::OpenCode {
            return super::opencode::valid_model(&self.model);
        }

        !self.model.is_empty()
            && self.model.len() <= MAX_MODEL_BYTES
            && self
                .model
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
    }
}

pub(super) trait SecretStore: Send + Sync {
    fn get(&self, provider: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError>;

    fn get_for_login(&self, provider: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        self.get(provider)
    }

    fn set(&self, provider: Provider, key: &[u8]) -> Result<(), AssistantError>;
    fn delete(&self, provider: Provider) -> Result<(), AssistantError>;
}

pub(super) struct Keychain {
    namespace: String,
}

impl Keychain {
    pub(super) fn new(profile_path: Option<&Path>) -> Self {
        let namespace = profile_path.map_or_else(
            || "default".into(),
            |path| {
                blake3::hash(path.as_os_str().as_encoded_bytes())
                    .to_hex()
                    .to_string()
            },
        );

        Self { namespace }
    }

    pub(super) fn account(&self, provider: Provider) -> Result<String, AssistantError> {
        let variable = provider
            .key_variable()
            .ok_or(AssistantError::ProviderCredentials)?;
        Ok(format!("{variable}:{}", self.namespace))
    }

    fn entry(&self, provider: Provider) -> Result<keyring::Entry, AssistantError> {
        let account = self.account(provider)?;

        keyring::Entry::new(KEYCHAIN_SERVICE, &account).map_err(|_| AssistantError::CredentialStore)
    }
}

#[derive(Clone, Copy)]
enum Access {
    Background,
    Interactive,
}

impl Keychain {
    fn read(
        &self,
        provider: Provider,
        access: Access,
    ) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        #[cfg(target_os = "linux")]
        {
            let _ = access;
            linux::read(&self.account(provider)?)
        }

        #[cfg(not(target_os = "linux"))]
        with_keychain_access(access, || match self.entry(provider)?.get_secret() {
            Ok(key) => Ok(Some(key.into())),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(AssistantError::CredentialStore),
        })
    }
}

#[cfg(target_os = "linux")]
#[path = "linux_credentials.rs"]
mod linux;

impl SecretStore for Keychain {
    fn get(&self, provider: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        self.read(provider, Access::Background)
    }

    fn get_for_login(&self, provider: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        self.read(provider, Access::Interactive)
    }

    fn set(&self, provider: Provider, key: &[u8]) -> Result<(), AssistantError> {
        with_keychain_access(Access::Interactive, || {
            self.entry(provider)?
                .set_secret(key)
                .map_err(|_| AssistantError::CredentialStore)
        })
    }

    fn delete(&self, provider: Provider) -> Result<(), AssistantError> {
        with_keychain_access(Access::Interactive, || {
            match self.entry(provider)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(_) => Err(AssistantError::CredentialStore),
            }
        })
    }
}

fn with_keychain_access<T>(
    access_mode: Access,
    operation: impl FnOnce() -> Result<T, AssistantError>,
) -> Result<T, AssistantError> {
    #[cfg(target_os = "macos")]
    let (_access, _interaction) = {
        use security_framework::os::macos::keychain::SecKeychain;

        // macOS's interaction setting is shared. Restore it before another operation starts.
        static ACCESS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let access = ACCESS.lock().map_err(|_| AssistantError::CredentialStore)?;
        let allowed =
            SecKeychain::user_interaction_allowed().map_err(|_| AssistantError::CredentialStore)?;
        let interaction = if allowed && matches!(access_mode, Access::Background) {
            Some(
                SecKeychain::disable_user_interaction()
                    .map_err(|_| AssistantError::CredentialStore)?,
            )
        } else {
            None
        };

        (access, interaction)
    };

    #[cfg(not(target_os = "macos"))]
    let _ = access_mode;

    operation()
}

pub(super) fn validate_key(key: &SecretString) -> Result<(), AssistantError> {
    let key = key.expose_secret();
    if key.is_empty()
        || key.len() > MAX_API_KEY_BYTES
        || !key.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(AssistantError::ProviderCredentials);
    }

    Ok(())
}

pub(super) fn resolve_key(
    provider: Provider,
    store: &dyn SecretStore,
    read_environment: fn(&str) -> Option<String>,
) -> Result<SecretString, AssistantError> {
    let variable = provider
        .key_variable()
        .ok_or(AssistantError::ProviderCredentials)?;

    // Only a missing entry permits fallback. A locked store or invalid key must stay visible.
    let key = match store.get(provider)? {
        Some(saved) => {
            let text = std::str::from_utf8(saved.expose_secret())
                .map_err(|_| AssistantError::ProviderCredentials)?;
            SecretString::from(text)
        }
        None => read_environment(variable)
            .map(SecretString::from)
            .ok_or(AssistantError::MissingApiKey)?,
    };
    validate_key(&key)?;

    Ok(key)
}
