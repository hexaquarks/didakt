use std::cell::{Cell, RefCell};
use std::future::Future;

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use secrecy::SecretString;
use tokio::runtime::Runtime;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::scrollbar::{ListScroll, Scroll, clamp_selection};

use super::commands::Command;
use super::copilot::{LoginPrompt, SignIn};
use super::provider::AssistantError;
use super::provider_api::{codex_models, model_label};
use super::provider_profile::{KeySource, MAX_API_KEY_BYTES, Profile, Provider, validate_key};
use super::provider_settings::{ProviderSettings, admit_login, save_connection};

#[path = "provider_login_view.rs"]
mod view;

const PROVIDERS: &[(Provider, &str)] = &[
    (Provider::OpenAi, "OpenAI / ChatGPT"),
    (Provider::Anthropic, "Anthropic / Claude"),
    (Provider::Ollama, "Ollama (local)"),
    (Provider::Gemini, "Google / Gemini"),
    (Provider::DeepSeek, "DeepSeek API"),
    (Provider::Copilot, "GitHub Copilot"),
    (Provider::OpenCode, "OpenCode"),
];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Method {
    CodexBrowser,
    Copilot(SignIn),
    NewKey,
}

const OPENAI_METHODS: &[Method] = &[Method::CodexBrowser, Method::NewKey];

fn remote_terminal() -> bool {
    let has = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    has("SSH_CONNECTION")
        || has("SSH_TTY")
        || (cfg!(target_os = "linux") && !has("DISPLAY") && !has("WAYLAND_DISPLAY"))
}

impl Method {
    fn label(self) -> &'static str {
        match self {
            Self::CodexBrowser => "Sign in with ChatGPT",
            Self::Copilot(SignIn::Browser) => "Sign in with your browser",
            Self::Copilot(SignIn::Device) => "Sign in with a device code",
            Self::NewKey => "Use an API key",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Step {
    ChooseProvider,
    ChooseMethod,
    EnterKey,
    ConnectingCodex,
    ConnectingCopilot,
    LoadingModels,
    ChooseModel,
    ConfirmFile(usize),
    Saving,
    Message,
}

pub(super) struct ProviderDialog {
    command: Command,
    step: Step,
    provider: Provider,
    key: Zeroizing<String>,
    key_rejected: bool,
    copilot_prompt: Option<LoginPrompt>,
    copilot_account: Option<String>,
    models: Vec<String>,
    filter: Option<String>,
    // Clearing the filter returns to the choice made before it.
    unfiltered: usize,
    selected: usize,
    body: Cell<Rect>,
    close: Cell<Rect>,
    scroll: RefCell<ListScroll>,
    message: String,
    empty_copilot_catalog: bool,
    job: Option<LoginJob>,
}

impl ProviderDialog {
    pub(super) fn open(command: Command, settings: &ProviderSettings, runtime: &Runtime) -> Self {
        let mut dialog = Self {
            command,
            ..Self::new()
        };
        match command {
            Command::Login => {}
            Command::Model => dialog.open_models(settings, runtime),
            Command::Logout => {
                let profile = Profile::new(Provider::Disconnected, "");
                dialog.save(profile, settings, runtime);
            }
        }

        dialog
    }

    fn new() -> Self {
        Self {
            command: Command::Login,
            step: Step::ChooseProvider,
            provider: Provider::OpenAi,
            key: Zeroizing::new(String::new()),
            key_rejected: false,
            copilot_account: None,
            copilot_prompt: None,
            models: Vec::new(),
            filter: None,
            unfiltered: 0,
            selected: 0,
            body: Cell::default(),
            close: Cell::default(),
            scroll: RefCell::default(),
            message: String::new(),
            empty_copilot_catalog: false,
            job: None,
        }
    }

    pub(super) fn message(message: impl Into<String>) -> Self {
        Self {
            step: Step::Message,
            message: message.into(),
            ..Self::new()
        }
    }

    pub(super) fn cancel_drag(&mut self) {
        self.scroll.get_mut().cancel_drag();
    }

    pub(super) fn accepts_key_paste(&self) -> bool {
        self.step == Step::EnterKey
    }

    pub(super) fn picking_model(&self) -> bool {
        matches!(self.step, Step::ChooseModel | Step::LoadingModels) || self.saving_model()
    }

    pub(super) fn saving_model(&self) -> bool {
        self.command == Command::Model && self.step == Step::Saving
    }

    fn open_models(&mut self, settings: &ProviderSettings, runtime: &Runtime) {
        let profile = match &settings.profile {
            Ok(profile) if profile.provider != Provider::Disconnected => profile,
            Ok(_) => {
                *self = Self::message(AssistantError::ProviderDisconnected.to_string());
                return;
            }
            Err(error) => {
                *self = Self::message(error.to_string());
                return;
            }
        };
        self.provider = profile.provider;
        self.copilot_account = profile.copilot_account().ok().map(str::to_owned);

        if self.provider == Provider::Codex {
            self.choose_models(codex_models(), settings);
        } else {
            self.start_models(settings, runtime);
        }
    }

    /// Return true when the dialog should close.
    pub(super) fn handle(
        &mut self,
        event: Event,
        settings: &ProviderSettings,
        runtime: &Runtime,
    ) -> bool {
        // A confirmed save can update disk and the credential store together. Let it finish.
        if self.step == Step::Saving {
            return false;
        }

        match event {
            Event::Paste(text) => {
                let text = Zeroizing::new(text);
                if self.accepts_key_paste() {
                    self.paste_key(text.trim());
                }

                false
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                self.handle_key(key, settings, runtime)
            }
            Event::Mouse(mouse) => self.handle_mouse(mouse, settings, runtime),
            _ => false,
        }
    }

    fn handle_mouse(
        &mut self,
        mouse: MouseEvent,
        settings: &ProviderSettings,
        runtime: &Runtime,
    ) -> bool {
        if self.scroll.get_mut().wheel(mouse) {
            let list = self.choice_area(self.body.get());
            let window = self.choice_window(list, self.choices().len());
            self.selected = clamp_selection(self.selected, &window);
            return false;
        }
        if let Some(update) = self.scroll.get_mut().mouse(mouse) {
            if let Scroll::To(window) = update {
                self.selected = clamp_selection(self.selected, &window);
            }
            return false;
        }

        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }

        let body = self.body.get();
        let position = Position::new(mouse.column, mouse.row);
        if self.step == Step::Message {
            return self.close.get().contains(position);
        }

        let area = self.choice_area(body);
        if !self.can_activate(body) || !area.contains(position) {
            return false;
        }

        let window = self.choice_window(area, self.choices().len());
        let selection = window.start + usize::from(mouse.row - area.y);
        if !window.contains(&selection) {
            return false;
        }

        self.selected = selection;
        self.activate(settings, runtime)
    }

    fn handle_key(
        &mut self,
        key: KeyEvent,
        settings: &ProviderSettings,
        runtime: &Runtime,
    ) -> bool {
        self.scroll.get_mut().cancel_drag();
        if key.code == KeyCode::Esc && self.filtering() {
            self.filter = None;
            self.select(self.unfiltered);
            return false;
        }
        if key.code == KeyCode::Esc
            || (key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL)
        {
            return true;
        }
        if key.code == KeyCode::Enter && key.kind == KeyEventKind::Press {
            let body = self.body.get();
            if !self.can_activate(body) {
                return false;
            }
            return self.activate(settings, runtime);
        }

        if self.step == Step::EnterKey {
            self.edit_key(key);
        } else if !self.edit_filter(key) {
            let choosing = matches!(
                self.step,
                Step::ChooseProvider
                    | Step::ChooseMethod
                    | Step::ChooseModel
                    | Step::ConfirmFile(_)
            );

            match (key.code, key.modifiers) {
                (KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab, _) => self.advance(false),
                (KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab, _) => self.advance(true),
                (KeyCode::Char('p'), KeyModifiers::CONTROL) if choosing => self.advance(false),
                (KeyCode::Char('n'), KeyModifiers::CONTROL) if choosing => self.advance(true),
                (KeyCode::Char('/'), _)
                    if self.step == Step::ChooseModel && !self.models.is_empty() =>
                {
                    self.filter = Some(String::new());
                    self.unfiltered = self.selected;
                }
                _ => {}
            }
        }

        false
    }

    fn filtering(&self) -> bool {
        self.step == Step::ChooseModel && self.filter.is_some()
    }

    /// Return true when the key changes the filter. Arrows still move through the list.
    fn edit_filter(&mut self, key: KeyEvent) -> bool {
        if self.step != Step::ChooseModel {
            return false;
        }
        let Some(filter) = &mut self.filter else {
            return false;
        };

        match key.code {
            KeyCode::Backspace => {
                filter.pop();
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                filter.push(character);
            }
            _ => return false,
        }

        let first = if filter.is_empty() {
            self.unfiltered
        } else {
            0
        };
        self.select(first);

        true
    }

    fn edit_key(&mut self, key: KeyEvent) {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return;
        }

        match key.code {
            KeyCode::Backspace => {
                self.key.pop();
                self.key_rejected = false;
            }
            KeyCode::Char(character) if !self.key_rejected => {
                if self.key.len() == MAX_API_KEY_BYTES {
                    self.reject_key("The API key is too long.");
                    return;
                }
                if !character.is_ascii_graphic() {
                    self.reject_key("No spaces or line breaks.");
                    return;
                }
                self.key.push(character);
            }
            _ => return,
        }
        self.message.clear();
    }

    fn paste_key(&mut self, key: &str) {
        if key.len() > MAX_API_KEY_BYTES {
            self.reject_key("The API key is too long.");
            return;
        }
        if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            self.reject_key("No spaces or line breaks.");
            return;
        }

        self.key.zeroize();
        self.key.push_str(key);
        self.key_rejected = false;
        self.message.clear();
    }

    fn reject_key(&mut self, message: &str) {
        self.key.zeroize();
        self.key_rejected = true;
        self.message = format!("{message} Press Backspace to type again.");
    }

    fn methods(&self) -> &[Method] {
        match self.provider {
            Provider::OpenAi => OPENAI_METHODS,
            Provider::Copilot => &[
                Method::Copilot(SignIn::Browser),
                Method::Copilot(SignIn::Device),
            ],
            _ => &[],
        }
    }

    fn choices(&self) -> Vec<&str> {
        match self.step {
            Step::ChooseProvider => PROVIDERS.iter().map(|(_, label)| *label).collect(),
            Step::ChooseMethod => self.methods().iter().map(|method| method.label()).collect(),
            Step::ConfirmFile(_) => vec!["Cancel", "Save plaintext key"],
            Step::ChooseModel => self
                .matching_models()
                .map(|id| model_label(self.provider, id))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Every word of the filter must appear in the name shown for the model.
    fn matching_models(&self) -> impl Iterator<Item = &String> {
        let filter = self.filter.as_deref().unwrap_or_default().to_lowercase();

        self.models.iter().filter(move |id| {
            let label = model_label(self.provider, id).to_lowercase();
            filter.split_whitespace().all(|word| label.contains(word))
        })
    }

    fn advance(&mut self, down: bool) {
        self.select(if down {
            (self.selected + 1).min(self.choices().len().saturating_sub(1))
        } else {
            self.selected.saturating_sub(1)
        });
    }

    fn select(&mut self, index: usize) {
        self.scroll.get_mut().reveal_selection();
        self.selected = index;
    }

    fn activate(&mut self, settings: &ProviderSettings, runtime: &Runtime) -> bool {
        *self.scroll.get_mut() = ListScroll::default();

        match self.step {
            Step::ChooseProvider => {
                self.provider = PROVIDERS[self.selected].0;
                self.selected = 0;

                match self.provider {
                    Provider::OpenAi => self.step = Step::ChooseMethod,
                    Provider::Copilot => {
                        self.step = Step::ChooseMethod;
                        if remote_terminal() {
                            self.advance(true);
                        }
                    }
                    Provider::Ollama | Provider::OpenCode => self.start_models(settings, runtime),
                    Provider::Anthropic | Provider::Gemini | Provider::DeepSeek => {
                        self.step = Step::EnterKey;
                    }
                    Provider::Codex | Provider::Disconnected => {
                        unreachable!("not in provider list")
                    }
                }
            }
            Step::ChooseMethod => self.activate_method(settings, runtime),
            Step::EnterKey if !self.key_rejected => self.start_models(settings, runtime),
            Step::ChooseModel => self.select_model(settings, runtime),
            Step::ConfirmFile(index) => {
                if self.selected == 0 {
                    return true;
                }
                if !self.body.get().is_empty() {
                    self.selected = index;
                    self.select_model(settings, runtime);
                }
            }
            Step::Message => return true,
            _ => {}
        }

        false
    }

    fn activate_method(&mut self, settings: &ProviderSettings, runtime: &Runtime) {
        self.message.clear();

        match self.methods()[self.selected] {
            Method::CodexBrowser => {
                let codex = settings.backends.codex.clone();
                self.job = Some(LoginJob::spawn(runtime, async move {
                    codex.connect().await?;
                    Ok(Outcome::CodexVerified)
                }));
                self.step = Step::ConnectingCodex;
            }
            Method::NewKey => self.step = Step::EnterKey,
            Method::Copilot(method) => self.start_copilot(settings, runtime, method),
        }
    }

    fn start_copilot(&mut self, settings: &ProviderSettings, runtime: &Runtime, method: SignIn) {
        self.step = Step::ConnectingCopilot;
        let previous = settings.profile.clone();
        let path = settings.path.clone();
        let (sender, receiver) = oneshot::channel();

        let mut job = LoginJob::spawn(runtime, async move {
            let account =
                super::copilot::login(method, sender, || admit_login(path.as_deref(), &previous))
                    .await?;

            Ok(Outcome::CopilotSignedIn(account))
        });
        job.prompt = Some(receiver);
        self.job = Some(job);
    }

    fn start_models(&mut self, settings: &ProviderSettings, runtime: &Runtime) {
        self.message.clear();
        self.empty_copilot_catalog = false;
        self.step = Step::LoadingModels;
        let backends = settings.backends.clone();

        if self.command == Command::Model {
            let profile = settings.profile.clone();
            let path = settings.path.clone();
            self.job = Some(LoginJob::spawn(runtime, async move {
                let models = backends.active_models(profile?, path).await?;
                Ok(Outcome::Models(models))
            }));
            return;
        }

        let provider = self.provider;
        if provider == Provider::Ollama {
            self.job = Some(LoginJob::spawn(runtime, async {
                let models = super::ollama::discover(|| Ok(None)).await?;
                Ok(Outcome::Models(models))
            }));
            return;
        }
        if provider == Provider::OpenCode {
            self.job = Some(LoginJob::spawn(runtime, async move {
                let registration = backends.opencode.as_deref();
                let models = super::opencode::discover(registration, || Ok(None)).await?;
                Ok(Outcome::Models(models))
            }));
            return;
        }

        let previous = settings.profile.clone();
        let path = settings.path.clone();

        if provider == Provider::Copilot {
            // The SDK can save a user without making them the default. Pin retries to that user.
            let account = self.copilot_account.clone();
            self.job = Some(LoginJob::spawn(runtime, async move {
                let expected = account.ok_or(AssistantError::CopilotLogin)?;
                let (_, models) = super::copilot::discover(Some(&expected), || {
                    admit_login(path.as_deref(), &previous)
                })
                .await?;

                Ok(Outcome::Models(models))
            }));
            return;
        }

        let key = SecretString::from(self.key.to_string());

        self.job = Some(LoginJob::spawn(runtime, async move {
            validate_key(&key)?;

            let models = backends
                .api
                .models(provider, &key, || admit_login(path.as_deref(), &previous))
                .await?;

            Ok(Outcome::Models(models))
        }));
    }

    fn choose_models(&mut self, models: Vec<String>, settings: &ProviderSettings) {
        if self.provider == Provider::Copilot
            && (models.is_empty() || models.iter().any(|id| !super::copilot::valid_model(id)))
        {
            self.recover(AssistantError::CopilotAccess);
            return;
        }

        self.selected = settings
            .profile
            .as_ref()
            .ok()
            .filter(|profile| profile.provider == self.provider)
            .filter(|profile| profile.copilot_account().ok() == self.copilot_account.as_deref())
            .and_then(|profile| models.iter().position(|model| *model == profile.model))
            .unwrap_or(0);
        self.models = models;
        self.step = Step::ChooseModel;
    }

    fn select_model(&mut self, settings: &ProviderSettings, runtime: &Runtime) {
        let Some(model) = self.matching_models().nth(self.selected).cloned() else {
            // A filter without matches leaves nothing to save. Only an empty catalog can retry.
            if self.models.is_empty() {
                self.start_models(settings, runtime);
            }
            return;
        };

        let mut profile = match (&self.command, &settings.profile) {
            (Command::Model, Ok(active)) => Profile {
                model,
                ..active.clone()
            },
            _ => Profile::new(self.provider, &model),
        };

        if self.provider == Provider::Copilot {
            let Some(account) = &self.copilot_account else {
                self.recover(AssistantError::CopilotLogin);
                return;
            };

            profile.key_source = KeySource::Copilot(account.clone());
        }

        if matches!(self.step, Step::ConfirmFile(_)) {
            profile.key_source = KeySource::PrivateFile;
        }

        self.save(profile, settings, runtime);
    }

    fn save(&mut self, mut profile: Profile, settings: &ProviderSettings, runtime: &Runtime) {
        let previous = settings.profile.clone();
        profile.credential_revision = match self.command {
            Command::Login => Some(Uuid::new_v4()),
            Command::Model => previous
                .as_ref()
                .ok()
                .and_then(|active| active.credential_revision),
            Command::Logout => None,
        };

        let path = settings.path.clone();
        let backends = settings.backends.clone();
        let command = self.command;
        let entered = (!self.key.is_empty()).then(|| SecretString::from(self.key.to_string()));

        self.job = Some(LoginJob::spawn(runtime, async move {
            tokio::task::spawn_blocking(move || {
                let warning = save_connection(
                    path.as_deref(),
                    previous,
                    &profile,
                    entered.as_ref(),
                    command,
                    &backends,
                )?;

                Ok(Outcome::ProfileSaved(profile, warning))
            })
            .await
            .map_err(|_| AssistantError::ProviderPreferences)?
        }));
        self.step = Step::Saving;
    }

    pub(super) fn poll(&mut self, settings: &mut ProviderSettings, runtime: &Runtime) -> LoginPoll {
        let Some(job) = &mut self.job else {
            return LoginPoll::Idle;
        };

        if let Some(receiver) = &mut job.prompt
            && let Ok(prompt) = receiver.try_recv()
        {
            self.copilot_prompt = Some(prompt);
            job.prompt = None;
            return LoginPoll::Redraw;
        }

        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return LoginPoll::Idle,
            Err(oneshot::error::TryRecvError::Closed) => Err(AssistantError::Unavailable),
        };
        self.job = None;
        self.copilot_prompt = None;

        match result {
            Ok(Outcome::Models(models)) => self.choose_models(models, settings),
            Ok(Outcome::CopilotSignedIn(account)) => {
                self.copilot_account = Some(account);
                self.start_models(settings, runtime);
            }
            Ok(Outcome::CodexVerified) => {
                let profile = match &settings.profile {
                    Ok(active) if active.provider == Provider::Codex => active.clone(),
                    _ => Profile::default(),
                };

                self.save(profile, settings, runtime);
            }
            Ok(Outcome::ProfileSaved(profile, warning)) => {
                self.key.zeroize();
                if self.command == Command::Model {
                    settings.profile = Ok(profile);
                    return LoginPoll::ModelSelected;
                }

                self.message = connection_message(&profile, warning);
                settings.profile = Ok(profile);
                self.step = Step::Message;
                return LoginPoll::ConnectionChanged;
            }
            Err(AssistantError::NoSecretService)
                if self.command == Command::Login
                    && self.step == Step::Saving
                    && !self.key.is_empty() =>
            {
                self.step = Step::ConfirmFile(self.selected);
                self.selected = 0;
                self.message.clear();
                self.body.set(Rect::default());
                *self.scroll.get_mut() = ListScroll::default();
            }
            Err(error) => self.recover(error),
        }

        LoginPoll::Redraw
    }

    fn recover(&mut self, error: AssistantError) {
        self.empty_copilot_catalog = self.provider == Provider::Copilot
            && self.step == Step::LoadingModels
            && error == AssistantError::NoProviderModels;

        self.message = match (self.step, error) {
            _ if self.empty_copilot_catalog => {
                "No models available yet. Check your Copilot plan on GitHub, then press Enter to retry.".into()
            }
            (Step::ConnectingCopilot, AssistantError::CopilotLogin) => {
                "GitHub sign-in failed. Try again.".into()
            }
            _ => error.to_string(),
        };

        self.step = match self.step {
            Step::ConnectingCodex | Step::ConnectingCopilot => Step::ChooseMethod,
            Step::LoadingModels
                if self.command == Command::Login && self.provider.key_variable().is_some() =>
            {
                Step::EnterKey
            }
            Step::LoadingModels => {
                self.models.clear();
                Step::ChooseModel
            }
            Step::Saving if !self.models.is_empty() => Step::ChooseModel,
            _ => Step::Message,
        };
    }
}

fn connection_message(profile: &Profile, warning: Option<AssistantError>) -> String {
    if let Some(error) = warning {
        return format!("Provider preferences saved. {error}");
    }
    if profile.provider == Provider::Disconnected {
        return "Disconnected from the provider.".into();
    }

    if let KeySource::Copilot(account) = &profile.key_source {
        return format!(
            "Connected to GitHub Copilot as @{account} with {}.",
            model_label(profile.provider, &profile.model)
        );
    }

    format!(
        "Connected to {} with {}.",
        profile.provider.label(),
        model_label(profile.provider, &profile.model)
    )
}

enum Outcome {
    CodexVerified,
    CopilotSignedIn(String),
    Models(Vec<String>),
    ProfileSaved(Profile, Option<AssistantError>),
}

pub(super) enum LoginPoll {
    Idle,
    Redraw,
    ModelSelected,
    ConnectionChanged,
}

struct LoginJob {
    task: JoinHandle<()>,
    prompt: Option<oneshot::Receiver<LoginPrompt>>,
    receiver: oneshot::Receiver<Result<Outcome, AssistantError>>,
}

impl LoginJob {
    fn spawn(
        runtime: &Runtime,
        request: impl Future<Output = Result<Outcome, AssistantError>> + Send + 'static,
    ) -> Self {
        let (sender, receiver) = oneshot::channel();
        let task = runtime.spawn(async move {
            let outcome = request.await;
            let _ = sender.send(outcome);
        });

        Self {
            task,
            receiver,
            prompt: None,
        }
    }
}

impl Drop for LoginJob {
    fn drop(&mut self) {
        self.task.abort();
    }
}
