use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::File;
use std::future::poll_fn;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::Stdio;
use std::time::Duration;

use copilot_sdk::rpc::{
    Account, AccountAuthenticateAdvanceRequest, AccountAuthenticateBeginRequest,
    AccountAuthenticateBeginRequestGitHub, AccountAuthenticateStep, AccountKind,
    AccountSetActiveRequest, AuthInfoType, AuthenticateMethod, ModelPolicyState, SessionAuthStatus,
    SessionModelList,
};
use copilot_sdk::session::Session;
use copilot_sdk::session_events::{
    AssistantIdleData, AssistantMessageData, AssistantMessageDeltaData,
    AssistantServiceTierWaitData, AssistantTurnEndData, AssistantTurnRetryData,
    AssistantTurnStartData, AssistantUsageData, ModelCallFailureData, ModelCallFailureSource,
    ModelCallFinishedData, ModelCallFinishedOutcome, ModelCallStartData, ModelProviderKind,
    SessionAutoModeResolvedData, SessionErrorData, SessionIdleData, SessionMode,
    SessionModelChangeData,
};
use copilot_sdk::{
    Client, ClientMode, CreateSessionOptions, ErrorKind, EventSubscription, GetAuthStatusResponse,
    MessageOptions, Model, ProtocolErrorKind, SessionErrorKind, SessionEvent, SystemMessageConfig,
};
use tempfile::TempDir;
use tokio::process::{Child, Command};
use tokio::time::timeout;

use super::answer_progress::MAX_ANSWER_BYTES;
use super::provider::{answer_schema, parse_answer};
use super::provider_profile::MAX_MODEL_BYTES;
use super::{Answer, AnswerProgress, AssistantError, AssistantPrompt};

#[cfg(test)]
mod tests;

const MAX_LOGIN_BYTES: usize = 39;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(75);

pub(super) fn valid_account(account: &str) -> bool {
    !account.is_empty()
        && account.len() <= MAX_LOGIN_BYTES
        && !account.starts_with('-')
        && !account.ends_with('-')
        && account
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub(super) const AUTO: &str = "auto";

pub(super) fn valid_model(model: &str) -> bool {
    if model.eq_ignore_ascii_case(AUTO) {
        return model == AUTO;
    }

    model.len() <= MAX_MODEL_BYTES
        && model.starts_with(|c: char| c.is_ascii_alphanumeric())
        && model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
}

pub(super) const DEVICE_PAGE: &str = "https://github.com/login/device";
const MAX_SIGN_IN_WAIT: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SignIn {
    Browser,
    Device,
}

pub(super) enum LoginPrompt {
    Browser,
    Device(zeroize::Zeroizing<String>),
}

// The SDK can report a fallback GitHub CLI token as authenticated. It is
// neither a selected Copilot account nor a reason to skip interactive login.
fn requires_interactive_login(status: &GetAuthStatusResponse) -> bool {
    !status.is_authenticated || status.auth_type.as_deref() == Some("gh-cli")
}

pub(super) async fn login(
    method: SignIn,
    prompt: tokio::sync::oneshot::Sender<LoginPrompt>,
    admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
) -> Result<String, AssistantError> {
    let (runtime, status) = timeout(DISCOVERY_TIMEOUT, async {
        let runtime = Runtime::connect(&admit_request).await?;
        let status = runtime.client.get_auth_status().await.map_err(sdk_error)?;
        Ok::<_, AssistantError>((runtime, status))
    })
    .await
    .map_err(|_| AssistantError::ProviderTimeout)??;

    if !requires_interactive_login(&status) {
        return github_login(status, None);
    }

    runtime.authorize(method, prompt, &admit_request).await
}

fn browser_url(
    step: AccountAuthenticateStep,
) -> Result<zeroize::Zeroizing<String>, AssistantError> {
    let AccountAuthenticateStep::OpenUrl(request) = step else {
        return Err(AssistantError::CopilotLogin);
    };

    // Only launch GitHub's authorization page. Keep the SDK's OAuth state
    // intact and out of the terminal, preferences and error messages.
    let url = zeroize::Zeroizing::new(request.url);
    if !url.starts_with("https://github.com/login/oauth/authorize?")
        || url.contains(char::is_whitespace)
        || url.contains(char::is_control)
        || url.contains('#')
    {
        return Err(AssistantError::CopilotLogin);
    }

    Ok(url)
}

fn open_sign_in(
    prompt: tokio::sync::oneshot::Sender<LoginPrompt>,
    launch: impl FnOnce() -> std::io::Result<()>,
) -> Result<(), AssistantError> {
    // A blocking task can stay queued after Escape drops the login dialog.
    if prompt.is_closed() {
        return Err(AssistantError::CopilotLogin);
    }

    launch().map_err(|_| AssistantError::CopilotBrowser)?;
    prompt
        .send(LoginPrompt::Browser)
        .map_err(|_| AssistantError::CopilotLogin)
}

fn device_challenge(
    step: AccountAuthenticateStep,
) -> Result<(zeroize::Zeroizing<String>, Duration), AssistantError> {
    let AccountAuthenticateStep::DeviceCode(device) = step else {
        return Err(AssistantError::CopilotLogin);
    };
    if device.verification_uri != DEVICE_PAGE
        || !valid_device_code(&device.user_code)
        || device.expires_in <= 0
    {
        return Err(AssistantError::CopilotLogin);
    }

    let wait = Duration::from_secs(device.expires_in as u64).min(MAX_SIGN_IN_WAIT);
    Ok((zeroize::Zeroizing::new(device.user_code), wait))
}

fn authorized_account(step: AccountAuthenticateStep) -> Result<String, AssistantError> {
    let AccountAuthenticateStep::Completed(result) = step else {
        return Err(AssistantError::CopilotLogin);
    };

    let account = result.account;
    if account.kind != AccountKind::GitHub || !account.supports_inference {
        return Err(AssistantError::CopilotAccess);
    }
    checked_login(Some(account.login), Some(account.host), None)
}

fn valid_device_code(code: &str) -> bool {
    // GitHub displays two groups of four characters separated by a hyphen.
    let Some((left, right)) = code.split_once('-') else {
        return false;
    };

    [left, right].iter().all(|group| {
        group.len() == 4
            && group
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    })
}

pub(super) async fn discover(
    expected_account: Option<&str>,
    admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
) -> Result<(String, Vec<String>), AssistantError> {
    timeout(DISCOVERY_TIMEOUT, async {
        let runtime = Runtime::connect(&admit_request).await?;
        let account = runtime.account(expected_account, &admit_request).await?;
        runtime.catalog(account, &admit_request).await
    })
    .await
    .map_err(|_| AssistantError::ProviderTimeout)?
}

pub(super) async fn answer(
    account: &str,
    model: &str,
    prompt: &AssistantPrompt,
    progress: AnswerProgress,
    admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
) -> Result<Answer, AssistantError> {
    timeout(ANSWER_TIMEOUT, async {
        let runtime = Runtime::connect(&admit_request).await?;
        let identity = runtime.account(Some(account), &admit_request).await?;
        let options = session_options(runtime.directory.path(), model, &prompt.instructions);
        let session = admitted(&admit_request, runtime.client.create_session(options)).await?;
        let mut events = session.subscribe();

        let models = runtime
            .models(&identity, Some(&session), &admit_request)
            .await?;
        let selected = models
            .iter()
            .find(|item| item.id == model)
            .ok_or(AssistantError::ProviderModel)?;

        let current = session
            .rpc()
            .model()
            .get_current()
            .await
            .map_err(sdk_error)?;
        if !selected.matches_current(current.model_id.as_deref(), current.provider_id.as_deref()) {
            return Err(AssistantError::ProviderModel);
        }

        runtime.revalidate(&identity, &admit_request).await?;

        // The session can resolve a different account from the runtime's default.
        let status = session
            .rpc()
            .git_hub_auth()
            .get_status()
            .await
            .map_err(sdk_error)?;
        verify_session(status, account)?;

        let message = MessageOptions::new(&prompt.input).with_response_schema(answer_schema());
        let request = admitted(&admit_request, session.send(message)).await?;
        if request.is_empty() {
            return Err(AssistantError::InvalidReply);
        }

        receive_answer(
            &mut events,
            &request,
            model,
            Some(&selected.provider),
            progress,
        )
        .await
    })
    .await
    .map_err(|_| AssistantError::ProviderTimeout)?
}

// The SDK caches models per client. Each discovery and answer gets a fresh runtime.
struct Runtime {
    client: Client,
    child: Child,
    directory: TempDir,
}

impl Runtime {
    async fn connect(
        admit_request: &impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<Self, AssistantError> {
        let executable = match env::var_os("COPILOT_CLI_PATH") {
            Some(path) => PathBuf::from(path),
            None => tokio::task::spawn_blocking(copilot_sdk::install_bundled_runtime)
                .await
                .ok()
                .flatten()
                .ok_or(AssistantError::CopilotRuntime)?,
        };
        if !executable.is_absolute() {
            return Err(AssistantError::CopilotRuntime);
        }

        let directory = tempfile::tempdir().map_err(|_| AssistantError::Unavailable)?;

        // Keep the user's Copilot login, but never inherit API keys, tokens or routing overrides.
        let mut command = Command::new(executable);
        command
            .args(["--server", "--stdio", "--no-auto-update"])
            .current_dir(directory.path())
            .env_clear()
            .env("COPILOT_TELEMETRY_DISABLED", "true")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for name in [
            "HOME",
            "PATH",
            "USERPROFILE",
            "SYSTEMROOT",
            #[cfg(windows)]
            "APPDATA",
            #[cfg(windows)]
            "LOCALAPPDATA",
            #[cfg(windows)]
            "TEMP",
            #[cfg(windows)]
            "TMP",
            "XDG_CONFIG_HOME",
        ] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        #[cfg(unix)]
        command.process_group(0);

        let guard = admit_request()?;
        let mut child = command
            .spawn()
            .map_err(|_| AssistantError::CopilotRuntime)?;
        drop(guard);

        let reader = child.stdout.take().ok_or(AssistantError::CopilotRuntime)?;
        let writer = child.stdin.take().ok_or(AssistantError::CopilotRuntime)?;
        let client =
            Client::from_streams(ClientMode::Empty, reader, writer, directory.path().into())
                .map_err(|_| AssistantError::CopilotRuntime)?;
        let runtime = Self {
            client,
            child,
            directory,
        };
        runtime
            .client
            .verify_protocol_version()
            .await
            .map_err(|_| AssistantError::CopilotRuntime)?;

        // The SDK tolerates an absent version, but the grouped session policy requires v4.
        if runtime.client.protocol_version() != Some(copilot_sdk::SDK_PROTOCOL_VERSION) {
            return Err(AssistantError::CopilotRuntime);
        }

        Ok(runtime)
    }

    async fn authorize(
        &self,
        method: SignIn,
        prompt: tokio::sync::oneshot::Sender<LoginPrompt>,
        admit_request: &impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<String, AssistantError> {
        let auth = self.client.rpc().account().authenticate();
        let request =
            AccountAuthenticateBeginRequest::GitHub(AccountAuthenticateBeginRequestGitHub {
                method: Some(match method {
                    SignIn::Browser => AuthenticateMethod::Web,
                    SignIn::Device => AuthenticateMethod::DeviceCode,
                }),
                ..Default::default()
            });
        let (advance, challenge) = timeout(DISCOVERY_TIMEOUT, async {
            let flow = admitted(admit_request, auth.begin(request)).await?;
            let advance = AccountAuthenticateAdvanceRequest {
                flow_id: flow.flow_id,
                allow_plaintext: None,
            };
            let step = admitted(admit_request, auth.advance(advance.clone())).await?;
            Ok::<_, AssistantError>((advance, step))
        })
        .await
        .map_err(|_| AssistantError::ProviderTimeout)??;

        let wait = match method {
            SignIn::Browser => {
                let url = browser_url(challenge)?;
                drop(admit_request()?);

                tokio::task::spawn_blocking(move || {
                    open_sign_in(prompt, || open::that_detached(url.as_str()))
                })
                .await
                .map_err(|_| AssistantError::CopilotBrowser)??;

                MAX_SIGN_IN_WAIT
            }
            SignIn::Device => {
                let (code, wait) = device_challenge(challenge)?;
                prompt
                    .send(LoginPrompt::Device(code))
                    .map_err(|_| AssistantError::CopilotLogin)?;

                wait
            }
        };

        // The runtime owns the browser callback or device polling. Never approve a plaintext credential store.
        let step = timeout(wait, admitted(admit_request, auth.advance(advance)))
            .await
            .map_err(|_| AssistantError::CopilotLogin)??;
        authorized_account(step)
    }

    async fn catalog(
        &self,
        account: Identity,
        admit_request: &impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<(String, Vec<String>), AssistantError> {
        let models = self.models(&account, None, admit_request).await?;
        self.revalidate(&account, admit_request).await?;

        Ok((
            account.login,
            models.into_iter().map(|model| model.id).collect(),
        ))
    }

    async fn account(
        &self,
        expected: Option<&str>,
        admit_request: &impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<Identity, AssistantError> {
        let status = self.client.get_auth_status().await.map_err(sdk_error)?;
        if !requires_interactive_login(&status) {
            return Identity::active(status, expected);
        }

        // Authorization can save a user without necessarily setting a default.
        // Only look up a user confirmed by sign-in or the selected profile.
        let login = expected.ok_or(AssistantError::CopilotLogin)?;
        let accounts = self.client.rpc().account();
        let saved = admitted(admit_request, accounts.list()).await?;
        let account_id = saved_account_id(saved, login)?;

        Ok(Identity {
            login: login.to_owned(),
            saved_account_id: Some(account_id),
        })
    }

    async fn revalidate(
        &self,
        identity: &Identity,
        admit_request: &impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<(), AssistantError> {
        if self.account(Some(&identity.login), admit_request).await? != *identity {
            return Err(AssistantError::CopilotLogin);
        }
        Ok(())
    }

    async fn models(
        &self,
        identity: &Identity,
        answer_session: Option<&Session>,
        admit_request: &impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<Vec<ModelChoice>, AssistantError> {
        // The session catalog includes Auto preferences and the account's provider roster,
        // even when GitHub offers no individually selectable models.
        let discovery;
        let session = if let Some(session) = answer_session {
            session
        } else {
            let options = isolated_session(self.directory.path());
            discovery = admitted(admit_request, self.client.create_session(options)).await?;
            &discovery
        };

        if let Some(account_id) = &identity.saved_account_id {
            let request = AccountSetActiveRequest {
                account_id: account_id.clone(),
            };
            admitted(admit_request, session.rpc().account().set_active(request)).await?;
        }

        let status = session
            .rpc()
            .git_hub_auth()
            .get_status()
            .await
            .map_err(sdk_error)?;
        verify_session(status, &identity.login)?;

        let catalog = admitted(admit_request, session.rpc().model().list()).await?;
        session_models(catalog)
    }
}

#[derive(Debug)]
struct ModelChoice {
    id: String,
    provider: String,
    sole_auto_provider: bool,
}

impl ModelChoice {
    fn matches_current(&self, model: Option<&str>, provider: Option<&str>) -> bool {
        if model != Some(self.id.as_str()) {
            return false;
        }

        // getCurrent can omit attribution. Only the session's own Auto configuration
        // can establish the route in that case, and only with one registered provider.
        match provider {
            Some(id) => id == self.provider,
            None => self.sole_auto_provider,
        }
    }
}

fn auto_provider(catalog: &SessionModelList) -> Option<&str> {
    let auto = catalog.auto.as_ref()?;
    let provider = auto.provider_id.as_deref()?;
    if provider.trim().is_empty() || auto.default_tier.trim().is_empty() {
        return None;
    }

    let mut providers = catalog
        .providers
        .as_ref()?
        .iter()
        .filter(|entry| entry.id == provider);
    if !matches!(providers.next()?.kind, ModelProviderKind::Copilot) || providers.next().is_some() {
        return None;
    }

    // We request the provider default only. Other tiers may be hidden or require a different plan.
    let mut defaults = auto
        .tiers
        .iter()
        .filter(|tier| tier.id == auto.default_tier);
    let tier = defaults.next()?;
    if defaults.next().is_some()
        || tier.r#type != AUTO
        || !tier.status.enabled
        || tier.status.picker_visible == Some(false)
    {
        return None;
    }

    Some(provider)
}

fn session_models(catalog: SessionModelList) -> Result<Vec<ModelChoice>, AssistantError> {
    let auto_provider = auto_provider(&catalog).map(str::to_owned);
    let models = catalog
        .list
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<Model>, _>>()
        .map_err(|_| AssistantError::InvalidReply)?;
    let mut choices = available_models(&models);

    // Never replace an explicit row rejected by policy, attribution or ambiguity.
    if catalog.auto.is_some() {
        choices
            .retain(|choice| choice.id != AUTO || Some(&choice.provider) == auto_provider.as_ref());
    }
    if let Some(provider) = auto_provider {
        let sole_auto_provider = matches!(catalog.providers.as_deref(), Some([_]));
        if let Some(choice) = choices.iter_mut().find(|choice| choice.id == AUTO) {
            choice.sole_auto_provider = sole_auto_provider;
        } else if !models
            .iter()
            .any(|model| model.id.eq_ignore_ascii_case(AUTO))
        {
            choices.push(ModelChoice {
                id: AUTO.into(),
                provider,
                sole_auto_provider,
            });
        }
    }

    if choices.is_empty() {
        return Err(AssistantError::NoProviderModels);
    }

    Ok(choices)
}

#[derive(PartialEq)]
struct Identity {
    login: String,
    saved_account_id: Option<String>,
}

impl Identity {
    fn active(
        status: GetAuthStatusResponse,
        expected: Option<&str>,
    ) -> Result<Self, AssistantError> {
        Ok(Self {
            login: github_login(status, expected)?,
            saved_account_id: None,
        })
    }
}

fn saved_account_id(accounts: Vec<Account>, login: &str) -> Result<String, AssistantError> {
    let matching = accounts.into_iter().filter(|account| {
        account.kind == AccountKind::GitHub
            && account.supports_inference
            && github_host(&account.host)
            && account.login.eq_ignore_ascii_case(login)
    });
    let mut ids = matching.map(|account| account.account_id);
    let id = ids.next().ok_or(AssistantError::CopilotLogin)?;
    if id.is_empty() || ids.next().is_some() {
        return Err(AssistantError::CopilotLogin);
    }

    Ok(id)
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // The runtime wrapper may have forked a separate process before cancellation.
        #[cfg(unix)]
        if let Some(pid) = self.child.id() {
            use nix::sys::signal::{Signal, killpg};
            use nix::unistd::Pid;

            let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
        }
        let _ = self.child.start_kill();
    }
}

async fn admitted<T>(
    admit_request: &impl Fn() -> Result<Option<File>, AssistantError>,
    operation: impl Future<Output = Result<T, copilot_sdk::Error>>,
) -> Result<T, AssistantError> {
    let mut lock = admit_request()?;
    let mut operation = pin!(operation);

    poll_fn(|context| {
        // Bind the first dispatch poll to the selected profile without locking out cancellation.
        let result = operation.as_mut().poll(context);
        drop(lock.take());
        result
    })
    .await
    .map_err(sdk_error)
}

fn github_login(
    status: GetAuthStatusResponse,
    expected: Option<&str>,
) -> Result<String, AssistantError> {
    if !status.is_authenticated || status.auth_type.as_deref() != Some("user") {
        return Err(AssistantError::CopilotLogin);
    }

    checked_login(status.login, status.host, expected)
}

fn verify_session(status: SessionAuthStatus, account: &str) -> Result<(), AssistantError> {
    if !status.is_authenticated
        || !matches!(status.auth_type, Some(AuthInfoType::User))
        || status.has_git_hub_token == Some(false)
    {
        return Err(AssistantError::CopilotLogin);
    }

    checked_login(status.login, status.host, Some(account))?;
    Ok(())
}

fn github_host(host: &str) -> bool {
    matches!(host, "github.com" | "https://github.com")
}

fn checked_login(
    login: Option<String>,
    host: Option<String>,
    expected: Option<&str>,
) -> Result<String, AssistantError> {
    let login = login.unwrap_or_default().to_ascii_lowercase();
    if !host.as_deref().is_some_and(github_host)
        || !valid_account(&login)
        || expected.is_some_and(|account| account != login)
    {
        return Err(AssistantError::CopilotLogin);
    }

    Ok(login)
}

fn available_models(models: &[Model]) -> Vec<ModelChoice> {
    let mut models: Vec<_> = models.iter().collect();
    models.sort_by(|left, right| left.id.cmp(&right.id));
    let mut available = Vec::new();
    for group in models.chunk_by(|left, right| left.id == right.id) {
        // The profile only stores an ID. Ambiguous IDs and mandatory warnings cannot be
        // represented safely in the picker.
        let [model] = group else {
            continue;
        };

        if let Some(provider) = &model.provider
            && eligible_model(model)
        {
            available.push(ModelChoice {
                id: model.id.clone(),
                provider: provider.id.clone(),
                sole_auto_provider: false,
            });
        }
    }

    available
}

fn eligible_model(model: &Model) -> bool {
    // The SDK omits attribution for configured BYOK models too.
    let github = model.provider.as_ref().is_some_and(|provider| {
        !provider.id.trim().is_empty() && matches!(provider.kind, ModelProviderKind::Copilot)
    });
    let enabled = model
        .policy
        .as_ref()
        .is_none_or(|policy| matches!(policy.state, ModelPolicyState::Enabled));

    github
        && enabled
        && valid_model(&model.id)
        && model.custom_model.is_none()
        && model.utility != Some(true)
        && model.warning_text.is_none()
}

fn session_options(directory: &Path, model: &str, instructions: &str) -> CreateSessionOptions {
    let system = SystemMessageConfig::new()
        .with_mode("replace")
        .with_content(instructions);

    let options = isolated_session(directory)
        .with_model(model)
        .with_system_message(system);

    // Auto is a routing choice. Restricting its candidates to the literal
    // "auto" leaves no concrete model for Copilot to select.
    if model == AUTO {
        return options;
    }

    options.with_policy(|policy| policy.with_allowed_models([model]))
}

fn isolated_session(directory: &Path) -> CreateSessionOptions {
    CreateSessionOptions::default()
        .with_working_directory(directory)
        .with_config_directory(directory)
        .with_enable_config_discovery(false)
        .with_events(|events| events.with_streaming(true))
        .with_instructions(|instructions| instructions.with_skip_custom_instructions(true))
        .with_hooks(|hooks| hooks.with_enable_host_hooks(false))
        .with_tools(|tools| tools.with_available_tools(Vec::<String>::new()))
        .with_mcp(|mcp| mcp.with_servers(Default::default()).with_enable_apps(false))
        .with_permissions(|permissions| permissions.deny_all_permissions())
}

async fn receive_answer(
    events: &mut EventSubscription,
    request: &str,
    model: &str,
    provider: Option<&str>,
    progress: AnswerProgress,
) -> Result<Answer, AssistantError> {
    let mut stream = Reply {
        provider,
        ..Reply::default()
    };

    loop {
        let event = events
            .recv()
            .await
            .map_err(|_| AssistantError::ProviderNetwork)?;
        if let Some(answer) = stream.accept(event, request, model, &progress)? {
            return Ok(answer);
        }
    }
}

// The SDK can report any subset of these identifiers. Their namespaces are distinct.
#[derive(Eq, Hash, PartialEq)]
enum CallId {
    Completion(String),
    Service(String),
    GitHub(String),
}

#[derive(PartialEq)]
enum CallRelation {
    Same,
    Different,
    Unknown,
}

// Missing IDs cannot confirm Auto or rule out an error for this answer.
fn call_relation(answer: &[CallId], usage: &[CallId]) -> CallRelation {
    let mut relation = CallRelation::Unknown;
    for id in usage {
        let corresponding = answer
            .iter()
            .find(|other| std::mem::discriminant(*other) == std::mem::discriminant(id));

        if let Some(other) = corresponding {
            if other != id {
                return CallRelation::Different;
            }
            relation = CallRelation::Same;
        }
    }

    relation
}

fn call_ids(
    completion: Option<String>,
    service: Option<String>,
    github: Option<String>,
) -> impl Iterator<Item = CallId> {
    [
        completion
            .filter(|id| !id.is_empty())
            .map(CallId::Completion),
        service.filter(|id| !id.is_empty()).map(CallId::Service),
        github.filter(|id| !id.is_empty()).map(CallId::GitHub),
    ]
    .into_iter()
    .flatten()
}

struct AutoCall {
    ids: Vec<CallId>,
    model: String,
    response_model: Option<String>,
    confirmed: bool,
}

impl AutoCall {
    fn confirms(&self, resolved: Option<&str>, answer: Option<&str>) -> bool {
        // Without a concrete resolution, isAuto proves the route but the
        // answering call and message must still agree on the producer.
        let Some(chosen) = resolved else {
            if !self.confirmed {
                return false;
            }

            let concrete = answer.filter(|id| *id != AUTO).unwrap_or(&self.model);
            return (self.model == AUTO || self.model == concrete)
                && self.response_model.as_deref().is_none_or(|id| {
                    id == AUTO || concrete == AUTO || matches_response_model(id, concrete)
                });
        };

        if self
            .response_model
            .as_deref()
            .is_some_and(|id| !matches_response_model(id, chosen))
        {
            return false;
        }

        // Resolution has no call ID. Without isAuto, require the concrete model
        // on both the answer and its correlated call.
        if !self.confirmed {
            return self.model == chosen && answer == Some(chosen);
        }

        // An explicitly Auto call may still report the virtual selection.
        let consistent = |id: &str| id == AUTO || id == chosen;
        consistent(&self.model) && answer.is_none_or(consistent)
    }
}

#[derive(Default)]
struct Reply<'a> {
    provider: Option<&'a str>,
    message_id: Option<String>,
    answer_turn: Option<String>,
    conflicting_turns: HashSet<String>,
    discarded_messages: HashSet<String>,
    outcomes: HashMap<String, ModelCallFinishedOutcome>,
    answer_ids: Vec<CallId>,
    auto_calls: Vec<AutoCall>,
    resolved_model: Option<String>,
    answer_model: Option<String>,
    call_errors: Vec<(Vec<CallId>, AssistantError)>,
    transport_retries: Vec<(Vec<CallId>, AssistantError)>,
    streamed: String,
    answer: Option<Answer>,
}

impl Reply<'_> {
    fn accept(
        &mut self,
        event: SessionEvent,
        request: &str,
        model: &str,
        progress: &AnswerProgress,
    ) -> Result<Option<Answer>, AssistantError> {
        use AssistantError::InvalidReply;

        if event.agent_id.as_deref().is_some_and(|id| !id.is_empty()) {
            return Err(InvalidReply);
        }

        match event.event_type.as_str() {
            "assistant.turn_start" => {
                let turn: AssistantTurnStartData = event.typed_data().ok_or(InvalidReply)?;
                check_reported_model(turn.model.as_deref(), model)?;
                self.bind_turn(turn.turn_id)?;
            }
            "assistant.turn_retry" => {
                let turn: AssistantTurnRetryData = event.typed_data().ok_or(InvalidReply)?;
                self.bind_turn(turn.turn_id)?;
                self.clear_attempt(progress);
                check_reported_model(turn.model.as_deref(), model)?;
            }
            "assistant.turn_end" => {
                let turn: AssistantTurnEndData = event.typed_data().ok_or(InvalidReply)?;
                self.bind_turn(turn.turn_id)?;
                check_reported_model(turn.model.as_deref(), model)?;
            }
            "assistant.service_tier_wait" => {
                let wait: AssistantServiceTierWaitData = event.typed_data().ok_or(InvalidReply)?;
                self.bind_turn(wait.turn_id)?;
                self.discard_refused_output(
                    wait.discarded_message_ids.unwrap_or_default(),
                    progress,
                );
                check_reported_model(wait.model.as_deref(), model)?;
            }
            "assistant.message_delta" => {
                let delta: AssistantMessageDeltaData = event.typed_data().ok_or(InvalidReply)?;
                self.check_message(delta.message_id)?;
                progress.push(&delta.delta_content)?;
                self.streamed.push_str(&delta.delta_content);
            }
            "assistant.usage" => {
                let usage: AssistantUsageData = event.typed_data().ok_or(InvalidReply)?;
                self.record_call_error(usage, model);
            }
            "assistant.message" => {
                let message: AssistantMessageData = event.typed_data().ok_or(InvalidReply)?;
                self.check_message(message.message_id)?;
                check_reported_model(message.model.as_deref(), model)?;
                if self.provider_changed(message.provider_id.as_deref()) {
                    return Err(AssistantError::ProviderModel);
                }

                // The SDK omits both chunk fields for a single, complete response.
                if message.originating_message_id.as_deref() != Some(request)
                    || message.chunk_index.is_some()
                    || message.chunk_count.is_some()
                    || message.tool_requests.is_some_and(|calls| !calls.is_empty())
                    || message.content.len() > MAX_ANSWER_BYTES
                    || (!self.streamed.is_empty() && self.streamed != message.content)
                {
                    return Err(InvalidReply);
                }

                if let Some(turn) = message.turn_id {
                    self.bind_turn(turn)?;
                }

                self.answer_model = message.model;
                self.answer_ids = call_ids(
                    message.api_call_id,
                    message.service_request_id,
                    message.request_id.map(|id| id.into_inner()),
                )
                .collect();
                self.answer = Some(parse_answer(message.content.as_bytes())?);
            }
            "model.call_start" => {
                // Background calls can use other models. Correlate with the answer at idle.
                let call: ModelCallStartData = event.typed_data().ok_or(InvalidReply)?;
                if call.parent_tool_call_id.is_none()
                    && check_reported_model(call.model.as_deref(), model).is_err()
                {
                    self.conflicting_turns.insert(call.turn_id);
                }
            }
            "model.call_finished" => {
                // A retry can supersede a rejection in the same turn. Await the last outcome.
                let dispatch: ModelCallFinishedData = event.typed_data().ok_or(InvalidReply)?;
                if self.answer_turn.as_ref() == Some(&dispatch.turn_id) {
                    if matches!(dispatch.outcome, ModelCallFinishedOutcome::Success) {
                        // The logical dispatch succeeded after a failed physical attempt.
                        self.transport_retries.clear();
                    } else {
                        self.clear_attempt(progress);
                    }
                }
                self.outcomes.insert(dispatch.turn_id, dispatch.outcome);
            }
            "model.call_failure" => {
                let failure: ModelCallFailureData = event.typed_data().ok_or(InvalidReply)?;
                if matches!(
                    failure.source,
                    ModelCallFailureSource::Subagent | ModelCallFailureSource::McpSampling
                ) {
                    return Ok(None);
                }

                let error = access_error(failure.status_code, "");
                let ids = call_ids(
                    failure.api_call_id,
                    failure.service_request_id,
                    failure.provider_call_id,
                );
                let retrying = matches!(
                    failure.websocket_attempt_disposition.as_deref(),
                    Some("stale_reconnect" | "lost_turn_retry" | "http_fallback")
                );
                if retrying {
                    self.transport_retries.push((ids.collect(), error));
                } else {
                    self.call_errors.push((ids.collect(), error));
                }
            }
            "assistant.idle" => {
                let idle: AssistantIdleData = event.typed_data().ok_or(InvalidReply)?;
                if idle.aborted == Some(true) {
                    return Err(InvalidReply);
                }
            }
            "session.idle" => {
                let idle: SessionIdleData = event.typed_data().ok_or(InvalidReply)?;
                // Autopilot can go idle between turns. We only request interactive answers.
                if idle.aborted == Some(true)
                    || !matches!(idle.mode, None | Some(SessionMode::Interactive))
                {
                    return Err(InvalidReply);
                }

                if self
                    .answer_turn
                    .as_ref()
                    .is_some_and(|turn| self.conflicting_turns.contains(turn))
                {
                    return Err(AssistantError::ProviderModel);
                }

                let outcome = self
                    .answer_turn
                    .as_ref()
                    .and_then(|turn| self.outcomes.get(turn));
                if !matches!(outcome, None | Some(ModelCallFinishedOutcome::Success)) {
                    return Err(InvalidReply);
                }

                if let Some((_, error)) = self
                    .call_errors
                    .iter()
                    .chain(&self.transport_retries)
                    .find(|(ids, _)| {
                        call_relation(&self.answer_ids, ids) != CallRelation::Different
                    })
                {
                    return Err(*error);
                }

                if model == AUTO && !self.confirmed_auto_answer() {
                    return Err(AssistantError::ProviderModel);
                }

                return self.answer.take().map(Some).ok_or(InvalidReply);
            }
            "session.auto_mode_resolved" if model == AUTO => {
                let resolution: SessionAutoModeResolvedData =
                    event.typed_data().ok_or(InvalidReply)?;

                // Copilot can echo the virtual selection before it reports the call.
                // This neither confirms a model nor supersedes a concrete resolution.
                if resolution.chosen_model == AUTO {
                    return Ok(None);
                }
                if !valid_model(&resolution.chosen_model) {
                    return Err(InvalidReply);
                }

                // Resolution events have no call ID. Only a retry can start a new choice.
                if let Some(previous) = &self.resolved_model
                    && previous != &resolution.chosen_model
                {
                    return Err(AssistantError::ProviderModel);
                }

                self.resolved_model = Some(resolution.chosen_model);
            }
            "session.model_change" => {
                let change: SessionModelChangeData = event.typed_data().ok_or(InvalidReply)?;
                if change.new_model != model || self.provider_changed(change.provider_id.as_deref())
                {
                    return Err(AssistantError::ProviderModel);
                }
            }
            "session.error" => {
                let error: SessionErrorData = event.typed_data().ok_or(InvalidReply)?;
                if error.error_type == "session_limits"
                    && error.error_code.as_deref() == Some("ai_credit_soft_cap_exhausted")
                {
                    return Err(AssistantError::ProviderQuota);
                }

                return Err(access_error(error.status_code, &error.error_type));
            }
            "abort" | "agent.interrupted" | "tool.execution_start" => return Err(InvalidReply),
            _ => {}
        }

        Ok(None)
    }

    fn confirmed_auto_answer(&self) -> bool {
        let mut matched = false;
        for call in &self.auto_calls {
            if call_relation(&self.answer_ids, &call.ids) != CallRelation::Same {
                continue;
            }

            if !call.confirms(self.resolved_model.as_deref(), self.answer_model.as_deref()) {
                return false;
            }
            matched = true;
        }

        matched
    }

    fn record_call_error(&mut self, usage: AssistantUsageData, model: &str) {
        // Usage can precede or follow the answer and include unrelated background calls.
        let wrong_provider = usage.provider.as_ref().is_some_and(|provider| {
            !matches!(provider.kind, ModelProviderKind::Copilot)
                || self.provider_changed(Some(&provider.id))
        });
        let byok = usage.is_byok == Some(true)
            || usage.byok_kind.is_some()
            || usage.model_provider.is_some();

        let wrong_model = if model == AUTO {
            usage.is_auto == Some(false)
                || !valid_model(&usage.model)
                || usage
                    .response_model
                    .as_deref()
                    .is_some_and(|id| !valid_model(id))
        } else {
            usage.is_auto == Some(true)
                || usage.model != model
                || usage
                    .response_model
                    .as_deref()
                    .is_some_and(|reported| !matches_response_model(reported, model))
        };

        let ids = call_ids(
            usage.api_call_id,
            usage.service_request_id,
            usage.provider_call_id,
        );
        let error = if wrong_model || byok || wrong_provider {
            AssistantError::ProviderModel
        } else if usage.content_filter_triggered == Some(true)
            || usage.finish_reason.is_some_and(|reason| reason != "stop")
        {
            AssistantError::InvalidReply
        } else {
            if model == AUTO {
                self.auto_calls.push(AutoCall {
                    ids: ids.collect(),
                    model: usage.model,
                    response_model: usage.response_model,
                    confirmed: usage.is_auto == Some(true),
                });
            }
            return;
        };

        self.call_errors.push((ids.collect(), error));
    }

    fn provider_changed(&self, reported: Option<&str>) -> bool {
        reported.is_some() && reported != self.provider
    }

    // This interactive request accepts one root turn. Retries keep the same identity.
    fn bind_turn(&mut self, turn: String) -> Result<(), AssistantError> {
        if turn.trim().is_empty() || self.answer_turn.as_ref().is_some_and(|id| id != &turn) {
            return Err(AssistantError::InvalidReply);
        }

        self.answer_turn = Some(turn);
        Ok(())
    }

    fn discard_refused_output(&mut self, ids: Vec<String>, progress: &AnswerProgress) {
        self.discarded_messages.extend(ids);
        let Some(message) = &self.message_id else {
            return;
        };
        if self.discarded_messages.contains(message) {
            self.clear_attempt(progress);
        }
    }

    fn clear_attempt(&mut self, progress: &AnswerProgress) {
        // A later successful dispatch must never validate the previous attempt's text.
        if let Some(message) = self.message_id.take() {
            self.discarded_messages.insert(message);
        }

        progress.clear();
        self.streamed.clear();
        self.answer = None;
        self.answer_ids.clear();
        self.call_errors.clear();
        self.transport_retries.clear();
        self.auto_calls.clear();
        self.resolved_model = None;
        self.answer_model = None;
    }

    fn check_message(&mut self, id: String) -> Result<(), AssistantError> {
        if id.is_empty()
            || self.discarded_messages.contains(&id)
            || self.answer.is_some()
            || self.message_id.as_ref().is_some_and(|seen| seen != &id)
        {
            return Err(AssistantError::InvalidReply);
        }
        self.message_id = Some(id);
        Ok(())
    }
}

fn matches_response_model(reported: &str, selected: &str) -> bool {
    use time::{Date, format_description::well_known::Iso8601};

    if reported == selected {
        return true;
    }

    // A provider can return a dated snapshot. Never accept a different variant by prefix alone.
    reported
        .strip_prefix(selected)
        .and_then(|suffix| suffix.strip_prefix('-'))
        .is_some_and(|date| {
            Date::parse(date, &Iso8601::DEFAULT).is_ok_and(|parsed| parsed.to_string() == date)
        })
}

fn check_reported_model(reported: Option<&str>, selected: &str) -> Result<(), AssistantError> {
    if selected == AUTO && reported.is_some_and(valid_model) {
        return Ok(());
    }

    if reported.is_some_and(|id| id != selected) {
        return Err(AssistantError::ProviderModel);
    }

    Ok(())
}

fn sdk_error(error: copilot_sdk::Error) -> AssistantError {
    match error.kind() {
        ErrorKind::Io
        | ErrorKind::Protocol(ProtocolErrorKind::RequestCancelled)
        | ErrorKind::Session(SessionErrorKind::EventLoopClosed) => AssistantError::ProviderNetwork,
        ErrorKind::Session(SessionErrorKind::Timeout(_)) => AssistantError::ProviderTimeout,
        ErrorKind::Session(SessionErrorKind::ModelSwitchConfirmationRequired) => {
            AssistantError::ProviderModel
        }
        ErrorKind::Json | ErrorKind::Protocol(_) => AssistantError::InvalidReply,
        ErrorKind::Rpc { code } => {
            let status = error
                .rpc_data()
                .and_then(|data| data.get("statusCode"))
                .and_then(|value| value.as_i64())
                .and_then(|value| i32::try_from(value).ok())
                .unwrap_or(*code);
            access_error(Some(status), "")
        }
        _ => AssistantError::CopilotAccess,
    }
}

// Runtime messages can include prompts and credentials. Only use structured classifications.
fn access_error(status: Option<i32>, kind: &str) -> AssistantError {
    match (status, kind) {
        (Some(401), _) | (_, "authentication" | "authentication_error") => {
            AssistantError::CopilotLogin
        }
        (Some(402 | 429), _) | (_, "quota" | "quota_exceeded" | "rate_limit") => {
            AssistantError::ProviderQuota
        }
        (Some(408 | 504), _) | (_, "timeout") => AssistantError::ProviderTimeout,
        (Some(500..=599), _) | (_, "network" | "network_error") => AssistantError::ProviderNetwork,
        (_, "model_not_found") => AssistantError::ProviderModel,
        _ => AssistantError::CopilotAccess,
    }
}
