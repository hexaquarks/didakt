use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use rustix::fs::Mode;
use secrecy::SecretString;

use super::*;

struct AbsentService;

impl SecretStore for AbsentService {
    fn get(&self, _: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        Err(AssistantError::NoSecretService)
    }

    fn set(&self, _: Provider, _: &[u8]) -> Result<(), AssistantError> {
        panic!("unavailable native service")
    }

    fn delete(&self, _: Provider) -> Result<(), AssistantError> {
        panic!("unavailable native service")
    }
}

struct Sandbox {
    root: tempfile::TempDir,
    profile: PathBuf,
    home: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().canonicalize().unwrap().join("home");

        // A group-writable umask must not turn the success fixture into an unsafe home.
        fs::DirBuilder::new()
            .mode(Mode::RWXU.bits() as _)
            .create(&home)
            .unwrap();
        assert_eq!(mode(&home), Mode::RWXU);

        Self {
            profile: root.path().join("library/assistant/provider.json"),
            root,
            home,
        }
    }

    fn keys(&self) -> PathBuf {
        self.home.join(".didakt-keys")
    }

    fn key(&self) -> PathBuf {
        let mut keys = self.keys().read_dir().unwrap();
        let path = keys.next().unwrap().unwrap().path();
        assert!(keys.next().is_none());
        path
    }

    fn assert_cleanup_finished(&self) {
        let profile = Profile::load(&self.profile).unwrap();
        let mut expected =
            (profile.key_source == KeySource::PrivateFile).then(|| self.private_record());

        let directory = self.profile.parent().unwrap();
        for entry in directory.read_dir().unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            assert_ne!(name, "provider-key-update");
            assert_ne!(name, "provider-key-logout");
            if name.to_string_lossy().starts_with("provider-private-") {
                assert_eq!(expected.take(), Some(entry.path()));
            }
        }

        assert!(expected.is_none());
    }

    fn private_record(&self) -> PathBuf {
        let revision = Profile::load(&self.profile)
            .unwrap()
            .credential_revision
            .unwrap();
        let record = self
            .profile
            .with_file_name(format!("provider-private-{revision}"));
        assert!(record.is_file());
        record
    }

    fn app(&self, endpoint: &str) -> Assistant {
        let mut app = local(&self.profile, endpoint, &Arc::default());
        app.providers.backends.private_home = Some(self.home.clone());
        app.providers.backends.store = Arc::new(AbsentService);
        app.providers.backends.environment = |_| panic!("unexpected environment fallback");
        app
    }
}

fn render(app: &Assistant, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| app.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    let screen = terminal.backend().to_string();
    assert!(!screen.contains("synthetic-key"));
    screen
}

fn catalog(provider: Provider) -> FixtureResponse {
    let body = match provider {
        Provider::OpenAi => json!({"data": [{"id": OPENAI_MODEL}]}),
        Provider::Anthropic => json!({"data": [{"id": ANTHROPIC_MODEL}], "has_more": false}),
        Provider::Gemini => json!({"models": [{
            "name": format!("models/{GEMINI_MODEL}"),
            "supportedGenerationMethods": ["generateContent"]
        }]}),
        Provider::DeepSeek => json!({"data": [{"id": "deepseek-flash"}]}),
        _ => unreachable!(),
    };
    json_response(200, body)
}

fn choose(app: &mut Assistant, index: usize, model: &str, key: &str) {
    if index == 0 {
        open_new_openai_key(app);
    } else {
        submit(app, "/login", None);
        for _ in 0..index {
            press(app, KeyCode::Down, None);
        }
        press(app, KeyCode::Enter, None);
    }

    assert!(app.handle_provider_dialog(Event::Paste(key.into())));
    press(app, KeyCode::Enter, None);
    wait_screen(app, &format!("› {model}"));
    press(app, KeyCode::Enter, None);
}

fn consent(app: &mut Assistant) {
    wait_screen(app, "› Cancel");
    press(app, KeyCode::Down, None);
    press(app, KeyCode::Enter, None);
    wait_screen(app, "Connected to");
    press(app, KeyCode::Esc, None);
}

#[test]
fn consent_is_explicit_for_each_provider_and_restart_keeps_the_approved_key() {
    for (provider, index, model) in [
        (Provider::OpenAi, 0, OPENAI_LABEL),
        (Provider::Anthropic, 1, ANTHROPIC_LABEL),
        (Provider::Gemini, 3, "Gemini Neon"),
        (Provider::DeepSeek, 4, "DeepSeek Flash"),
    ] {
        let sandbox = Sandbox::new();
        let (endpoint, requests) = http_fixture((0..3).map(|_| catalog(provider)).collect());
        let mut app = sandbox.app(&endpoint);

        choose(&mut app, index, model, "synthetic-key");
        wait_screen(&mut app, "› Cancel");
        for (width, height) in [(144, 43), (120, 32), (58, 14)] {
            let screen = render(&app, width, height);
            assert!(screen.contains("plaintext"));
            assert!(screen.contains("~/.didakt-keys"));
            assert!(screen.contains("› Cancel"));
            assert!(screen.contains("Save plaintext key"));
            if width == 144 {
                assert!(screen.contains("Select"));
                assert!(screen.contains("Move"));
            }
        }
        press(&mut app, KeyCode::Enter, None);
        assert!(!sandbox.keys().exists());
        assert!(!sandbox.profile.exists());

        choose(&mut app, index, model, "synthetic-key");
        consent(&mut app);
        assert_eq!(mode(&sandbox.keys()), Mode::RWXU);
        assert_eq!(mode(&sandbox.key()), Mode::RUSR | Mode::WUSR);
        assert!(
            !fs::read_to_string(&sandbox.profile)
                .unwrap()
                .contains("synthetic-key")
        );

        let mut reopened = sandbox.app(&endpoint);
        reopened.providers.backends.store = Arc::new(LockedStore);
        submit(&mut reopened, "/model", None);
        wait_screen(&mut reopened, &format!("› {model}"));
        for _ in 0..3 {
            let request = requests.recv_timeout(DEADLINE).unwrap();
            assert!(request.headers.contains("synthetic-key"));
        }
        press(&mut reopened, KeyCode::Esc, None);
        submit(&mut reopened, "/logout", None);
        wait_screen(&mut reopened, "Disconnected");
        assert!(sandbox.keys().read_dir().unwrap().next().is_none());
    }
}

fn mode(path: &Path) -> Mode {
    Mode::from_raw_mode(path.metadata().unwrap().mode() as _)
}

#[test]
fn locked_flash_retry_and_service_return_never_silently_write_plaintext() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
    let mut app = sandbox.app(&endpoint);
    app.providers.backends.store = Arc::new(LockedStore);

    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    wait_screen(&mut app, "credential store");
    assert!(render_dialog(&app).contains("› DeepSeek Flash"));
    assert!(
        !sandbox
            .profile
            .with_file_name("provider-key-update")
            .exists()
    );

    app.providers.backends.store = Arc::new(AbsentService);
    press(&mut app, KeyCode::Enter, None);
    wait_screen(&mut app, "› Cancel");
    press(&mut app, KeyCode::Down, None);
    assert!(!render(&app, 20, 5).contains("Save plaintext key"));
    // Keep the clipped frame active. The press helper redraws at full size before Enter.
    assert!(app.handle_provider_dialog(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert!(!sandbox.keys().exists());
    assert!(render_dialog(&app).contains("› Save plaintext key"));

    let store = Arc::new(MemoryStore::default());
    app.providers.backends.store = store.clone();
    press(&mut app, KeyCode::Enter, None);
    wait_screen(&mut app, "› DeepSeek Flash");
    assert!(!sandbox.keys().exists());
    assert!(!sandbox.profile.exists());

    press(&mut app, KeyCode::Enter, None);
    wait_screen(&mut app, "Connected to DeepSeek API");
    assert!(store.get(Provider::DeepSeek).unwrap().is_some());
}

#[test]
fn unsafe_missing_and_corrupt_private_files_do_not_fall_back() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![catalog(Provider::OpenAi)]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 0, OPENAI_LABEL, "synthetic-key");
    consent(&mut app);

    let key = sandbox.key();
    let check = |expected: &str| {
        let mut reopened = sandbox.app(&endpoint);
        reopened.providers.backends.store = Arc::new(LockedStore);
        submit(&mut reopened, "/model", None);
        wait_screen(&mut reopened, expected);
    };

    let permissions = key.metadata().unwrap().permissions();
    fs::set_permissions(&key, fs::Permissions::from_mode(Mode::RWXU.bits() as _)).unwrap();
    check("ownership");
    fs::set_permissions(&key, permissions).unwrap();
    fs::write(&key, "invalid key").unwrap();
    check("Replace it with /login");
    fs::remove_file(&key).unwrap();
    check("Use /login");

    fs::remove_dir(sandbox.keys()).unwrap();
    check("Use /login");
    fs::DirBuilder::new()
        .mode(Mode::RWXU.bits() as _)
        .create(sandbox.keys())
        .unwrap();
    symlink(&sandbox.profile, &key).unwrap();
    check("ownership");

    let moved = sandbox.home.join("moved");
    fs::rename(sandbox.keys(), &moved).unwrap();
    symlink(moved, sandbox.keys()).unwrap();
    check("ownership");
}

#[test]
fn retirement_rejects_unsafe_keys_before_committing_replacement_or_logout() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) =
        http_fixture(vec![catalog(Provider::OpenAi), catalog(Provider::OpenAi)]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 0, OPENAI_LABEL, "synthetic-key");
    consent(&mut app);

    let original = fs::read(&sandbox.profile).unwrap();
    let key = sandbox.key();
    choose(&mut app, 0, OPENAI_LABEL, "replacement");
    wait_screen(&mut app, "› Cancel");

    // Conditions can change while the consent dialog is open.
    let unsafe_mode = Mode::RUSR | Mode::WUSR | Mode::ROTH;
    fs::set_permissions(&key, fs::Permissions::from_mode(unsafe_mode.bits() as _)).unwrap();

    press(&mut app, KeyCode::Down, None);
    press(&mut app, KeyCode::Enter, None);
    wait_screen(&mut app, "ownership");
    assert_eq!(fs::read(&sandbox.profile).unwrap(), original);
    sandbox.assert_cleanup_finished();

    let mut reopened = sandbox.app(&endpoint);
    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "ownership");
    assert_eq!(fs::read(&sandbox.profile).unwrap(), original);
    assert!(fs::read_to_string(sandbox.key()).unwrap() == "synthetic-key");
    sandbox.assert_cleanup_finished();
}

#[test]
fn retirement_allows_logout_when_the_key_or_directory_is_already_missing() {
    for remove_directory in [false, true] {
        let sandbox = Sandbox::new();
        let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
        let mut app = sandbox.app(&endpoint);
        choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
        consent(&mut app);

        let record = sandbox.private_record();
        fs::remove_file(sandbox.key()).unwrap();
        if remove_directory {
            fs::remove_dir(sandbox.keys()).unwrap();
        }

        let mut reopened = sandbox.app(&endpoint);
        submit(&mut reopened, "/logout", None);
        wait_screen(&mut reopened, "Disconnected");
        assert!(!record.exists());
        assert_eq!(sandbox.keys().exists(), !remove_directory);
        sandbox.assert_cleanup_finished();
    }
}

#[test]
fn replacement_and_switch_retire_only_the_previous_private_revision() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![
        catalog(Provider::OpenAi),
        catalog(Provider::OpenAi),
        catalog(Provider::DeepSeek),
    ]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 0, OPENAI_LABEL, "synthetic-key");
    consent(&mut app);
    let first = sandbox.key();

    choose(&mut app, 0, OPENAI_LABEL, "synthetic-key-2");
    wait_screen(&mut app, "› Cancel");
    assert!(first.exists());
    consent(&mut app);
    assert!(!first.exists());
    let second = sandbox.key();
    assert!(fs::read_to_string(&second).unwrap() == "synthetic-key-2");

    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key-3");
    consent(&mut app);
    assert!(!second.exists());
    assert!(fs::read_to_string(sandbox.key()).unwrap() == "synthetic-key-3");
}

struct FailingWrite {
    store: MemoryStore,
    refuse_restore: bool,
    external_change: bool,
    discard_staging: Option<PathBuf>,
}

impl SecretStore for FailingWrite {
    fn get(&self, provider: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        let saved = self.store.get(provider)?;
        if self.external_change
            && saved
                .as_ref()
                .is_some_and(|key| key.expose_secret() == b"replacement")
        {
            // Simulate an external client changing the verified key before profile commit.
            self.store.set(provider, b"external")?;
        }
        Ok(saved)
    }

    fn set(&self, provider: Provider, key: &[u8]) -> Result<(), AssistantError> {
        if key == b"replacement" {
            self.store.set(provider, key)?;
            if let Some(directory) = &self.discard_staging {
                for entry in directory.read_dir().unwrap() {
                    let entry = entry.unwrap();
                    if entry.file_name().to_string_lossy().starts_with(".tmp") {
                        fs::remove_file(entry.path()).unwrap();
                    }
                }
                return Ok(());
            }

            return Err(AssistantError::CredentialStore);
        }
        if self.refuse_restore {
            return Err(AssistantError::CredentialStore);
        }
        self.store.set(provider, key)
    }

    fn delete(&self, _: Provider) -> Result<(), AssistantError> {
        panic!("the prior key must be restored")
    }
}

#[test]
fn malformed_native_key_blocks_requests_but_allows_explicit_repair_and_logout() {
    for malformed in [b"synthetic-key\n".as_slice(), b"\xff"] {
        check_native_repair(malformed);
    }
}

fn check_native_repair(malformed: &[u8]) {
    let sandbox = Sandbox::new();
    let provider = Provider::DeepSeek;
    let profile = Profile::new(provider, "deepseek-flash");
    let path = &sandbox.profile;
    profile.stage(path).unwrap().persist(path).unwrap();

    let (endpoint, requests) = http_fixture(vec![catalog(provider), catalog(provider)]);
    let mut app = sandbox.app(&endpoint);
    let store = Arc::new(FailingWrite {
        store: MemoryStore::default(),
        refuse_restore: false,
        external_change: false,
        discard_staging: Some(path.parent().unwrap().to_owned()),
    });
    store.store.set(provider, malformed).unwrap();
    app.providers.backends.store = store.clone();

    let rejected = crate::assistant::provider_settings::save_connection(
        Some(path),
        Profile::load(path),
        &profile,
        Some(&SecretString::from("invalid key")),
        crate::assistant::commands::Command::Login,
        &app.providers.backends,
    );
    assert!(matches!(rejected, Err(AssistantError::ProviderCredentials)));

    choose(&mut app, 4, "DeepSeek Flash", "replacement");
    wait_screen(&mut app, "Could not load or save provider preferences");
    assert_eq!(Profile::load(path).unwrap(), profile);
    let restored = store.get(provider).unwrap().unwrap();
    assert!(restored.expose_secret() == malformed);
    sandbox.assert_cleanup_finished();

    let mut reopened = sandbox.app(&endpoint);
    let native = Arc::new(MemoryStore::default());
    native.set(provider, restored.expose_secret()).unwrap();
    reopened.providers.backends.store = native.clone();
    submit(&mut reopened, "/model", None);
    wait_screen(&mut reopened, "invalid or rejected");
    press(&mut reopened, KeyCode::Esc, None);

    choose(&mut reopened, 4, "DeepSeek Flash", "new-key");
    wait_screen(&mut reopened, "Connected to DeepSeek API");
    let saved = native.get(provider).unwrap().unwrap();
    assert!(saved.expose_secret() == b"new-key");
    for expected in ["replacement", "new-key"] {
        let request = requests.recv_timeout(DEADLINE).unwrap();
        assert!(request.headers.contains(expected));
    }

    press(&mut reopened, KeyCode::Esc, None);
    native.set(provider, malformed).unwrap();
    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected");
    assert!(native.get(provider).unwrap().is_none());
    sandbox.assert_cleanup_finished();
}

#[test]
fn failed_native_replacement_restores_the_key_or_blocks_requests() {
    for (refuse_restore, discard_staging, error) in [
        (false, false, "credential store"),
        (true, false, "update was interrupted"),
        (false, true, "Could not load or save provider preferences"),
    ] {
        let sandbox = Sandbox::new();
        let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
        let mut app = sandbox.app(&endpoint);
        let store = Arc::new(FailingWrite {
            store: MemoryStore::default(),
            refuse_restore,
            external_change: false,
            discard_staging: discard_staging.then(|| sandbox.profile.parent().unwrap().to_owned()),
        });
        store.store.set(Provider::DeepSeek, b"prior").unwrap();
        app.providers.backends.store = store.clone();

        choose(&mut app, 4, "DeepSeek Flash", "replacement");
        wait_screen(&mut app, error);
        assert!(!sandbox.profile.exists());
        assert!(!sandbox.keys().exists());
        let marker = sandbox.profile.with_file_name("provider-key-update");
        assert_eq!(marker.exists(), refuse_restore);
        let current = store.get(Provider::DeepSeek).unwrap().unwrap();
        assert_eq!(current.expose_secret() == b"prior", !refuse_restore);
    }
}

#[test]
fn a_stale_consent_cannot_overwrite_another_windows_key() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) =
        http_fixture(vec![catalog(Provider::OpenAi), catalog(Provider::OpenAi)]);
    let mut first = sandbox.app(&endpoint);
    let mut second = sandbox.app(&endpoint);

    for app in [&mut first, &mut second] {
        choose(app, 0, OPENAI_LABEL, "synthetic-key");
        wait_screen(app, "› Cancel");
    }

    consent(&mut first);
    let saved = sandbox.key();
    press(&mut second, KeyCode::Down, None);
    press(&mut second, KeyCode::Enter, None);
    wait_screen(&mut second, "changed in another window");
    assert_eq!(sandbox.key(), saved);
}

#[test]
fn group_writable_home_blocks_even_an_explicit_save() {
    let sandbox = Sandbox::new();
    let unsafe_mode = Mode::RWXU | Mode::WGRP;
    fs::set_permissions(
        &sandbox.home,
        fs::Permissions::from_mode(unsafe_mode.bits() as _),
    )
    .unwrap();

    let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    wait_screen(&mut app, "› Cancel");
    press(&mut app, KeyCode::Down, None);
    press(&mut app, KeyCode::Enter, None);
    wait_screen(&mut app, "home directory");
    assert!(!sandbox.keys().exists());
    assert!(!sandbox.profile.exists());

    fs::set_permissions(
        &sandbox.home,
        fs::Permissions::from_mode(Mode::RWXU.bits() as _),
    )
    .unwrap();
    press(&mut app, KeyCode::Enter, None);
    consent(&mut app);
    assert!(sandbox.key().is_file());
}

#[test]
fn copying_preferences_to_another_library_does_not_grant_key_access() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);

    let mut other = Sandbox::new();
    other.home = sandbox.home.clone();
    fs::create_dir_all(other.profile.parent().unwrap()).unwrap();
    fs::copy(&sandbox.profile, &other.profile).unwrap();

    let mut reopened = other.app(&endpoint);
    submit(&mut reopened, "/model", None);
    wait_screen(&mut reopened, "Use /login");
    assert!(sandbox.key().is_file());
}

#[test]
fn plaintext_keys_never_enter_an_existing_checkout() {
    for kind in ["directory", "file", "dangling symlink"] {
        let sandbox = Sandbox::new();
        fs::DirBuilder::new()
            .mode(Mode::RWXU.bits() as _)
            .create(sandbox.keys())
            .unwrap();
        let git = sandbox.keys().join(".git");
        match kind {
            "directory" => fs::create_dir(&git).unwrap(),
            "file" => fs::write(&git, "gitdir: elsewhere").unwrap(),
            _ => symlink("missing", &git).unwrap(),
        }

        let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
        let mut app = sandbox.app(&endpoint);
        choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
        wait_screen(&mut app, "› Cancel");
        press(&mut app, KeyCode::Down, None);
        press(&mut app, KeyCode::Enter, None);
        wait_screen(&mut app, "outside projects");
        assert_eq!(sandbox.key(), git);
        assert!(!sandbox.profile.exists());
    }
}

#[test]
fn first_save_waits_for_nested_library_directories_even_on_retry() {
    use crate::assistant::commands::Command;
    use crate::assistant::provider_settings::{FAIL_PARENT_SYNC, save_connection};

    for private in [false, true] {
        let mut sandbox = Sandbox::new();
        let ancestor = sandbox.root.path().join("first-use");
        sandbox.profile = ancestor.join("library/assistant/provider.json");
        let path = &sandbox.profile;
        let (endpoint, _requests) = http_fixture(vec![]);
        let mut app = sandbox.app(&endpoint);
        let store = Arc::new(MemoryStore::default());
        if !private {
            app.providers.backends.store = store.clone();
        }

        let provider = Provider::DeepSeek;
        let save = || {
            let mut profile = Profile::new(provider, "deepseek-flash");
            profile.credential_revision = Some(uuid::Uuid::new_v4());
            if private {
                profile.key_source = KeySource::PrivateFile;
            }

            save_connection(
                Some(path),
                Profile::load(path),
                &profile,
                Some(&"synthetic-key".into()),
                Command::Login,
                &app.providers.backends,
            )
        };

        assert!(!ancestor.exists());
        FAIL_PARENT_SYNC.set(Some(ancestor));
        for _ in 0..2 {
            assert_eq!(save(), Err(AssistantError::LibrarySync));
            assert!(!path.exists());
            assert!(!path.with_file_name("provider-key-update").exists());
            assert!(store.get(provider).unwrap().is_none());
            if private {
                assert!(sandbox.keys().read_dir().unwrap().next().is_none());
            }
        }
        FAIL_PARENT_SYNC.set(None);

        assert!(save().unwrap().is_none());
        assert_eq!(store.get(provider).unwrap().is_some(), !private);
        if private {
            assert!(sandbox.key().is_file());
        }
        sandbox.assert_cleanup_finished();
    }
}

#[test]
fn search_only_parent_allows_login_replacement_and_logout() {
    use crate::assistant::commands::Command;
    use crate::assistant::provider_settings::save_connection;

    for private in [false, true] {
        let mut sandbox = Sandbox::new();
        let parent = sandbox.root.path().join("provisioned");
        let library = parent.join("library");
        fs::create_dir_all(&library).unwrap();
        sandbox.profile = library.join("assistant/provider.json");
        let path = &sandbox.profile;
        let (endpoint, _requests) = http_fixture(vec![]);
        let mut app = sandbox.app(&endpoint);
        let store = Arc::new(MemoryStore::default());
        if !private {
            app.providers.backends.store = store.clone();
        }

        fs::set_permissions(&parent, fs::Permissions::from_mode(0o100)).unwrap();
        let provider = Provider::DeepSeek;
        for key in ["synthetic-key", "synthetic-replacement"] {
            let mut active = Profile::new(provider, "deepseek-flash");
            active.credential_revision = Some(uuid::Uuid::new_v4());
            if private {
                active.key_source = KeySource::PrivateFile;
            }

            let result = save_connection(
                Some(path),
                Profile::load(path),
                &active,
                Some(&key.into()),
                Command::Login,
                &app.providers.backends,
            );
            assert_eq!(result, Ok(None));
            assert_eq!(Profile::load(path).unwrap(), active);
            sandbox.assert_cleanup_finished();
        }

        let active = Profile::load(path).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o300)).unwrap();
        for command in [Command::Login, Command::Logout] {
            if private && command == Command::Logout {
                // Private logout commits the disconnected profile before deletion.
                continue;
            }

            let result = save_connection(
                Some(path),
                Ok(active.clone()),
                &active,
                Some(&"never-stored".into()),
                command,
                &app.providers.backends,
            );
            assert_eq!(result, Err(AssistantError::LibrarySync));
            assert_eq!(Profile::load(path).unwrap(), active);
            sandbox.assert_cleanup_finished();
        }
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o100)).unwrap();

        let result = save_connection(
            Some(path),
            Profile::load(path),
            &Profile::new(Provider::Disconnected, ""),
            None,
            Command::Logout,
            &app.providers.backends,
        );
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(result, Ok(None));
        assert!(store.get(provider).unwrap().is_none());
        if private {
            assert!(sandbox.keys().read_dir().unwrap().next().is_none());
        }
        sandbox.assert_cleanup_finished();
    }
}

fn logout_account(path: &Path) -> String {
    crate::assistant::provider_profile::Keychain::new(Some(path))
        .account(Provider::DeepSeek)
        .unwrap()
}

struct RefusingDelete(PathBuf);

impl SecretStore for RefusingDelete {
    fn get(&self, _: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        Ok(Some(b"prior".to_vec().into()))
    }

    fn set(&self, _: Provider, _: &[u8]) -> Result<(), AssistantError> {
        panic!("the prior key is intact")
    }

    fn delete(&self, _: Provider) -> Result<(), AssistantError> {
        assert_eq!(Profile::load(&self.0)?.provider, Provider::DeepSeek);
        let marker = self.0.with_file_name("provider-key-logout");
        assert_eq!(fs::read_to_string(marker).unwrap(), logout_account(&self.0));
        Err(AssistantError::CredentialStore)
    }
}

#[test]
fn native_logout_blocks_requests_before_deletion_and_restores_a_refused_logout() {
    let sandbox = Sandbox::new();
    let active = Profile::new(Provider::DeepSeek, "deepseek-flash");
    active
        .stage(&sandbox.profile)
        .unwrap()
        .persist(&sandbox.profile)
        .unwrap();

    let (endpoint, _requests) = http_fixture(vec![]);
    let mut app = sandbox.app(&endpoint);
    app.providers.backends.store = Arc::new(RefusingDelete(sandbox.profile.clone()));
    submit(&mut app, "/logout", None);

    // The Linux recovery message wraps across two rows in the logout dialog.
    let expected = AssistantError::CredentialStore.to_string();
    wait_for(
        &mut app,
        |app| {
            let screen = render_dialog(app);
            let message = screen
                .lines()
                .filter_map(|line| line.split('│').nth(1))
                .flat_map(str::split_whitespace)
                .collect::<Vec<_>>()
                .join(" ");

            message.contains(&expected)
        },
        &expected,
    );

    assert_eq!(Profile::load(&sandbox.profile).unwrap(), active);
    assert!(
        !sandbox
            .profile
            .with_file_name("provider-key-logout")
            .exists()
    );
}

#[test]
fn interrupted_native_logout_remains_retryable_on_either_side_of_deletion() {
    for already_deleted in [false, true] {
        let sandbox = Sandbox::new();
        let path = &sandbox.profile;
        let provider = Provider::DeepSeek;
        let active = Profile::new(provider, "deepseek-flash");
        active.stage(path).unwrap().persist(path).unwrap();

        let store = Arc::new(MemoryStore::default());
        store.set(Provider::Gemini, b"neighbor").unwrap();
        if !already_deleted {
            store.set(provider, b"prior").unwrap();
        }
        fs::write(
            path.with_file_name("provider-key-logout"),
            logout_account(path),
        )
        .unwrap();

        let (endpoint, _requests) = http_fixture(vec![]);
        let mut reopened = sandbox.app(&endpoint);
        reopened.providers.backends.store = store.clone();
        submit(&mut reopened, "/model", None);
        wait_screen(&mut reopened, "Retry /logout");
        press(&mut reopened, KeyCode::Esc, None);

        let switch = crate::assistant::provider_settings::save_connection(
            Some(path),
            Profile::load(path),
            &Profile::new(Provider::Ollama, "local-model"),
            None,
            crate::assistant::commands::Command::Login,
            &reopened.providers.backends,
        );
        assert!(switch.unwrap_err().to_string().contains("Retry /logout"));
        assert_eq!(Profile::load(path).unwrap(), active);
        assert_eq!(store.get(provider).unwrap().is_none(), already_deleted);

        submit(&mut reopened, "/logout", None);
        wait_screen(&mut reopened, "Disconnected");
        assert_eq!(
            Profile::load(path).unwrap().provider,
            Provider::Disconnected
        );
        assert!(store.get(provider).unwrap().is_none());
        let neighbor = store.get(Provider::Gemini).unwrap().unwrap();
        assert!(neighbor.expose_secret() == b"neighbor");
        sandbox.assert_cleanup_finished();
    }
}

#[test]
fn interrupted_logout_requires_the_original_native_account() {
    let sandbox = Sandbox::new();
    let path = &sandbox.profile;
    let marker = path.with_file_name("provider-key-logout");
    let active = Profile::new(Provider::DeepSeek, "deepseek-flash");
    let disconnected = Profile::new(Provider::Disconnected, "");
    active.stage(path).unwrap().persist(path).unwrap();
    fs::write(&marker, logout_account(path)).unwrap();

    let store = Arc::new(MemoryStore::default());
    store.set(Provider::DeepSeek, b"prior").unwrap();
    store.set(Provider::Gemini, b"neighbor").unwrap();
    let (endpoint, _requests) = http_fixture(vec![]);
    let mut app = sandbox.app(&endpoint);
    app.providers.backends.store = store.clone();

    let retry = |settings: &Path| {
        crate::assistant::provider_settings::save_connection(
            Some(settings),
            Profile::load(settings),
            &disconnected,
            None,
            crate::assistant::commands::Command::Logout,
            &app.providers.backends,
        )
    };
    let refuse = |settings: &Path| {
        let before = fs::read(settings).ok();
        let error = retry(settings).unwrap_err();
        assert!(error.to_string().contains("original library"));
        assert_eq!(fs::read(settings).ok(), before);
        assert_eq!(fs::read_to_string(&marker).unwrap(), logout_account(path));
        for provider in [Provider::DeepSeek, Provider::Gemini] {
            assert!(store.get(provider).unwrap().is_some());
        }
    };

    let alias = sandbox.root.path().join("alias");
    symlink(sandbox.root.path().join("library"), &alias).unwrap();
    refuse(&alias.join("assistant/provider.json"));

    fs::remove_file(path).unwrap();
    refuse(path);
    fs::write(path, b"{").unwrap();
    refuse(path);

    let other = Profile::new(Provider::Gemini, "gemini-model");
    other.stage(path).unwrap().persist(path).unwrap();
    refuse(path);
    disconnected.stage(path).unwrap().persist(path).unwrap();
    refuse(path);

    // After profile commit, only an already deleted entry permits cleanup.
    store.delete(Provider::DeepSeek).unwrap();
    assert!(retry(path).unwrap().is_none());
    assert!(!marker.exists());
    assert!(store.get(Provider::Gemini).unwrap().is_some());
}

#[test]
fn private_logout_retires_a_safe_file_even_when_the_key_is_malformed() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);

    let key = sandbox.key();
    fs::write(&key, [0xff]).unwrap();
    let mut reopened = sandbox.app(&endpoint);
    submit(&mut reopened, "/model", None);
    wait_screen(&mut reopened, "Replace it with /login");
    press(&mut reopened, KeyCode::Esc, None);

    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected");
    assert!(!key.exists());
    sandbox.assert_cleanup_finished();
}

#[test]
fn reconnect_after_interrupted_logout_retires_only_the_disconnected_key() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![
        catalog(Provider::DeepSeek),
        catalog(Provider::DeepSeek),
    ]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);
    let retired = sandbox.key();
    drop(app);

    // Interrupt logout after committing disconnection but before deleting the file.
    let cleanup = sandbox.private_record();
    let disconnected = Profile::new(Provider::Disconnected, "");
    disconnected
        .stage(&sandbox.profile)
        .unwrap()
        .persist(&sandbox.profile)
        .unwrap();

    let mut reopened = sandbox.app(&endpoint);
    assert_eq!(reopened.providers.profile, Ok(disconnected));
    choose(&mut reopened, 4, "DeepSeek Flash", "synthetic-key-2");
    consent(&mut reopened);
    assert!(!retired.exists());
    assert!(!cleanup.exists());
    assert!(fs::read_to_string(sandbox.key()).unwrap() == "synthetic-key-2");

    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected");
    assert!(sandbox.keys().read_dir().unwrap().next().is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn failed_private_key_removal_undoes_native_replacement() {
    for interrupted in [false, true] {
        check_removal_failure(interrupted, b"synthetic-key");
        check_removal_failure(interrupted, &[0xff]);
    }
}

#[cfg(target_os = "macos")]
fn check_removal_failure(interrupted: bool, contents: &[u8]) {
    // An immutable file has valid ownership and mode but cannot be unlinked.
    struct ImmutableKey(PathBuf);

    impl Drop for ImmutableKey {
        fn drop(&mut self) {
            set_flags(&self.0, "nouchg");
        }
    }

    fn set_flags(path: &Path, flags: &str) {
        let status = std::process::Command::new("/usr/bin/chflags")
            .arg(flags)
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![
        catalog(Provider::DeepSeek),
        catalog(Provider::DeepSeek),
    ]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);

    let original = fs::read(&sandbox.profile).unwrap();
    let key = ImmutableKey(sandbox.key());
    fs::write(&key.0, contents).unwrap();
    set_flags(&key.0, "uchg");

    let marker = sandbox.profile.with_file_name("provider-key-update");
    if interrupted {
        fs::write(&marker, b"").unwrap();
    }

    let switch = crate::assistant::provider_settings::save_connection(
        Some(&sandbox.profile),
        Profile::load(&sandbox.profile),
        &Profile::new(Provider::Ollama, "local-model"),
        None,
        crate::assistant::commands::Command::Login,
        &app.providers.backends,
    );
    assert_eq!(switch, Err(AssistantError::PrivateKeyFile));
    assert!(fs::read(&sandbox.profile).unwrap() == original);
    assert!(fs::read(sandbox.key()).unwrap() == contents);
    assert_eq!(marker.exists(), interrupted);

    let store = Arc::new(MemoryStore::default());
    store.set(Provider::DeepSeek, b"prior").unwrap();
    app.providers.backends.store = store.clone();
    choose(&mut app, 4, "DeepSeek Flash", "replacement");
    wait_screen(&mut app, "ownership");

    assert!(fs::read(&sandbox.profile).unwrap() == original);
    assert!(fs::read(sandbox.key()).unwrap() == contents);
    let saved = store.get(Provider::DeepSeek).unwrap().unwrap();
    assert!(saved.expose_secret() == b"prior");

    assert_eq!(marker.exists(), interrupted);
    if interrupted {
        fs::remove_file(marker).unwrap();
    }
    sandbox.assert_cleanup_finished();
}

#[test]
fn native_reconnect_retires_a_missing_private_directory() {
    let sandbox = Sandbox::new();
    let (endpoint, requests) = http_fixture((0..3).map(|_| catalog(Provider::DeepSeek)).collect());
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);

    fs::remove_file(sandbox.key()).unwrap();
    fs::remove_dir(sandbox.keys()).unwrap();

    app.providers.backends.store = Arc::new(MemoryStore::default());
    choose(&mut app, 4, "DeepSeek Flash", "replacement");
    wait_screen(&mut app, "Connected to DeepSeek API");
    press(&mut app, KeyCode::Esc, None);

    sandbox.assert_cleanup_finished();
    assert!(!sandbox.keys().try_exists().unwrap());

    submit(&mut app, "/model", None);
    wait_screen(&mut app, "› DeepSeek Flash");
    for expected in ["synthetic-key", "replacement", "replacement"] {
        let request = requests.recv_timeout(DEADLINE).unwrap();
        assert!(request.headers.contains(expected));
    }

    press(&mut app, KeyCode::Esc, None);
    submit(&mut app, "/logout", None);
    wait_screen(&mut app, "Disconnected");
}

#[cfg(target_os = "macos")]
#[test]
fn copied_private_profile_can_disconnect_without_a_local_key() {
    let original = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
    let mut app = original.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);
    drop(app);

    let copy = Sandbox::new();
    fs::create_dir_all(copy.profile.parent().unwrap()).unwrap();
    fs::copy(&original.profile, &copy.profile).unwrap();
    let record = original.private_record();
    fs::copy(
        &record,
        copy.profile.with_file_name(record.file_name().unwrap()),
    )
    .unwrap();

    let mut reopened = copy.app(&endpoint);
    reopened.providers.backends.private_home = None;
    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected");
    assert_eq!(
        Profile::load(&copy.profile).unwrap().provider,
        Provider::Disconnected
    );
    copy.assert_cleanup_finished();
    assert!(record.is_file());
    assert!(fs::read_to_string(original.key()).unwrap() == "synthetic-key");
}

#[cfg(target_os = "macos")]
#[test]
fn copied_private_profile_allows_explicit_native_reconnection_on_mac() {
    let original = Sandbox::new();
    let copy = Sandbox::new();
    let (endpoint, requests) = http_fixture((0..4).map(|_| catalog(Provider::DeepSeek)).collect());
    let mut app = original.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);
    drop(app);

    fs::create_dir_all(copy.profile.parent().unwrap()).unwrap();
    fs::copy(&original.profile, &copy.profile).unwrap();
    let mut reopened = copy.app(&endpoint);
    reopened.providers.backends.private_home = None;
    reopened.providers.backends.store = Arc::new(MemoryStore::default());

    choose(&mut reopened, 4, "DeepSeek Flash", "replacement");
    wait_screen(&mut reopened, "Connected to DeepSeek API");
    press(&mut reopened, KeyCode::Esc, None);
    copy.assert_cleanup_finished();

    submit(&mut reopened, "/model", None);
    wait_screen(&mut reopened, "› DeepSeek Flash");
    press(&mut reopened, KeyCode::Esc, None);

    choose(&mut reopened, 4, "DeepSeek Flash", "second-key");
    wait_screen(&mut reopened, "Connected to DeepSeek API");
    press(&mut reopened, KeyCode::Esc, None);
    for expected in ["synthetic-key", "replacement", "replacement", "second-key"] {
        let request = requests.recv_timeout(DEADLINE).unwrap();
        assert!(request.headers.contains(expected));
    }

    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected");
    assert!(fs::read_to_string(original.key()).unwrap() == "synthetic-key");
}

#[test]
fn failed_profile_commit_preserves_an_external_native_replacement() {
    let sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![catalog(Provider::DeepSeek)]);
    let mut app = sandbox.app(&endpoint);
    let store = Arc::new(FailingWrite {
        store: MemoryStore::default(),
        refuse_restore: false,
        external_change: true,
        discard_staging: Some(sandbox.profile.parent().unwrap().to_owned()),
    });
    store.store.set(Provider::DeepSeek, b"prior").unwrap();
    app.providers.backends.store = store.clone();

    choose(&mut app, 4, "DeepSeek Flash", "replacement");
    wait_screen(&mut app, "update was interrupted");
    assert!(
        sandbox
            .profile
            .with_file_name("provider-key-update")
            .exists()
    );
    assert!(!sandbox.profile.exists());
    let saved = store.get(Provider::DeepSeek).unwrap().unwrap();
    assert!(saved.expose_secret() == b"external");
}

#[test]
fn interrupted_private_repair_can_resume_with_corrupt_preferences() {
    for wrote_key in [false, true] {
        let sandbox = Sandbox::new();
        let (endpoint, _requests) = http_fixture(vec![
            catalog(Provider::DeepSeek),
            catalog(Provider::DeepSeek),
        ]);
        let mut app = sandbox.app(&endpoint);
        choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
        consent(&mut app);
        drop(app);

        // A pending revision can outlive a crash on either side of the key write.
        let record = sandbox.private_record();
        let pending = sandbox.key();
        if !wrote_key {
            fs::remove_file(&pending).unwrap();
        }
        fs::write(&sandbox.profile, b"{").unwrap();
        fs::write(sandbox.profile.with_file_name("provider-key-update"), b"").unwrap();

        let mut reopened = sandbox.app(&endpoint);
        choose(&mut reopened, 4, "DeepSeek Flash", "replacement");
        wait_screen(&mut reopened, "› Cancel");
        assert_eq!(pending.exists(), wrote_key);
        assert!(record.exists());

        consent(&mut reopened);
        sandbox.assert_cleanup_finished();
        assert!(!pending.exists());
        assert!(fs::read_to_string(sandbox.key()).unwrap() == "replacement");
    }
}

#[test]
fn logout_finishes_interrupted_private_repair_after_disconnection() {
    check_logout_with_corrupt_preferences(true);
}

#[test]
fn logout_retires_a_completed_private_save_after_preferences_are_corrupted() {
    check_logout_with_corrupt_preferences(false);
}

fn check_logout_with_corrupt_preferences(interrupted: bool) {
    let sandbox = Sandbox::new();
    let mut other = Sandbox::new();
    other.home = sandbox.home.clone();
    let (endpoint, _requests) = http_fixture(vec![
        catalog(Provider::DeepSeek),
        catalog(Provider::DeepSeek),
    ]);

    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);
    drop(app);

    let pending = sandbox.key();

    if interrupted {
        sandbox.private_record();
        fs::write(sandbox.profile.with_file_name("provider-key-update"), b"").unwrap();
    }
    fs::write(&sandbox.profile, b"{").unwrap();

    let mut independent = other.app(&endpoint);
    choose(&mut independent, 4, "DeepSeek Flash", "other-library");
    consent(&mut independent);

    let mut reopened = sandbox.app(&endpoint);
    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected");
    assert_eq!(
        Profile::load(&sandbox.profile).unwrap().provider,
        Provider::Disconnected
    );
    sandbox.assert_cleanup_finished();
    assert!(!pending.exists());
    assert!(fs::read_to_string(other.key()).unwrap() == "other-library");
}

#[test]
fn private_key_survives_missing_preferences_until_a_change_commits() {
    let sandbox = Sandbox::new();
    let (endpoint, requests) = http_fixture((0..4).map(|_| catalog(Provider::DeepSeek)).collect());
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);
    drop(app);

    let key = sandbox.key();
    let record = sandbox.private_record();
    let backup = sandbox.profile.with_extension("backup");
    fs::rename(&sandbox.profile, &backup).unwrap();

    let mut reopened = sandbox.app(&endpoint);
    choose(&mut reopened, 4, "DeepSeek Flash", "replacement");
    wait_screen(&mut reopened, "› Cancel");
    press(&mut reopened, KeyCode::Enter, None);
    assert!(key.exists() && record.exists());

    reopened.providers.backends.store = Arc::new(LockedStore);
    choose(&mut reopened, 4, "DeepSeek Flash", "replacement");
    wait_screen(&mut reopened, "credential store");
    assert!(key.exists() && record.exists());
    drop(reopened);

    fs::rename(backup, &sandbox.profile).unwrap();
    let mut restored = sandbox.app(&endpoint);
    submit(&mut restored, "/model", None);
    wait_screen(&mut restored, "› DeepSeek Flash");
    for expected in [
        "synthetic-key",
        "replacement",
        "replacement",
        "synthetic-key",
    ] {
        let request = requests.recv_timeout(DEADLINE).unwrap();
        assert!(request.headers.contains(expected));
    }
}

#[test]
fn private_key_replacement_through_a_library_alias_retires_the_original() {
    let mut sandbox = Sandbox::new();
    let (endpoint, _requests) = http_fixture(vec![
        catalog(Provider::DeepSeek),
        catalog(Provider::DeepSeek),
    ]);
    let mut app = sandbox.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);
    drop(app);

    let original = sandbox.key();
    let root = sandbox.root.path();
    symlink(root.join("library"), root.join("alias")).unwrap();
    sandbox.profile = root.join("alias/assistant/provider.json");

    let mut reopened = sandbox.app(&endpoint);
    choose(&mut reopened, 4, "DeepSeek Flash", "replacement");
    consent(&mut reopened);
    assert!(!original.exists());
    assert!(fs::read_to_string(sandbox.key()).unwrap() == "replacement");

    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected");
    sandbox.assert_cleanup_finished();
    assert!(sandbox.keys().read_dir().unwrap().next().is_none());
}

#[test]
fn linked_preferences_do_not_grant_another_library_private_key_access() {
    let original = Sandbox::new();
    let mut other = Sandbox::new();
    other.home = original.home.clone();
    let (endpoint, requests, remaining) = observed_http_fixture(vec![catalog(Provider::DeepSeek)]);
    let mut app = original.app(&endpoint);
    choose(&mut app, 4, "DeepSeek Flash", "synthetic-key");
    consent(&mut app);
    drop(app);
    requests.recv_timeout(DEADLINE).unwrap();

    let saved = fs::read(&original.profile).unwrap();
    let record = original.private_record();
    let linked = other.profile.parent().unwrap();
    fs::create_dir_all(linked.parent().unwrap()).unwrap();
    symlink(original.profile.parent().unwrap(), linked).unwrap();

    for command in ["/model", "/logout"] {
        let mut reopened = other.app(&endpoint);
        submit(&mut reopened, command, None);
        wait_screen(&mut reopened, "assistant folder is a symlink");
        assert_no_extra_connection(&remaining);
        assert!(fs::read(&original.profile).unwrap() == saved);
        assert!(record.exists());
        assert!(fs::read_to_string(original.key()).unwrap() == "synthetic-key");
    }
}
