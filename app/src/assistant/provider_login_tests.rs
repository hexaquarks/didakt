use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    layout::{Position, Rect},
};
use secrecy::{ExposeSecret, SecretSlice};
use serde_json::{Value, json};

use crate::assistant::prompt::{AssistantPrompt, PromptKind};
use crate::assistant::provider::answer_schema;
use crate::assistant::provider_api::ApiProviders;
use crate::assistant::provider_profile::{
    KeySource, MAX_API_KEY_BYTES, Profile, Provider, SecretStore,
};
use crate::assistant::{AssistantError, PaperEvidence, ReplyUpdate};
use crate::paper::PaperId;

use super::Assistant;

#[path = "provider_login_deepseek_tests.rs"]
mod deepseek;

#[path = "provider_login_opencode_tests.rs"]
mod opencode;

#[cfg(unix)]
#[path = "provider_persistence_tests.rs"]
mod persistence;

const DEADLINE: Duration = Duration::from_secs(5);
const GEMINI_KEY: &str = "gemini-fixture-key";
const GEMINI_MODEL: &str = "gemini-4-neon";
const OPENAI_KEY: &str = "openai-fixture-key";
const ANTHROPIC_KEY: &str = "anthropic-fixture-key";
const OPENAI_MODEL: &str = "gpt-6.3-astra";
const OPENAI_LABEL: &str = "GPT-6.3 Astra";
const ANTHROPIC_MODEL: &str = "claude-fable-5-2";
const ANTHROPIC_LABEL: &str = "Claude Fable 5.2";
const SCREEN: Rect = Rect::new(0, 0, 100, 20);

#[test]
fn control_navigation_clamps_slash_suggestions() {
    let profile = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
    type_text(&mut assistant, "/", None);

    control(&mut assistant, 'p');
    assert!(render_suggestions(&assistant).contains("› /login"));
    control(&mut assistant, 'n');
    assert!(render_suggestions(&assistant).contains("› /logout"));
    control(&mut assistant, 'n');
    control(&mut assistant, 'n');
    control(&mut assistant, 'n');
    assert!(render_suggestions(&assistant).contains("› /level"));
    control(&mut assistant, 'p');
    assert!(render_suggestions(&assistant).contains("› /model"));

    press(&mut assistant, KeyCode::Up, None);
    control(&mut assistant, 'p');
    assert!(render_suggestions(&assistant).contains("› /login"));
    press(&mut assistant, KeyCode::Esc, None);
    assert!(!assistant.handle_key(
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
        None
    ));
    assert!(!render_suggestions(&assistant).contains("/login"));
}

#[test]
fn control_navigation_clamps_provider_selection_and_leaves_key_entry_alone() {
    let profile = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
    submit(&mut assistant, "/login", None);
    control(&mut assistant, 'p');
    assert!(render_dialog(&assistant).contains("› OpenAI / ChatGPT"));
    control(&mut assistant, 'n');
    assert!(render_dialog(&assistant).contains("› Anthropic / Claude"));
    press(&mut assistant, KeyCode::Enter, None);

    let navigation_letters = "jkhlnp";
    type_text(&mut assistant, navigation_letters, None);
    control(&mut assistant, 'n');
    control(&mut assistant, 'p');

    let dialog = render_dialog(&assistant);
    assert!(dialog.contains("Enter an API key"));
    assert!(dialog.contains("› ****** "));
    assert!(!dialog.contains(navigation_letters));
}

#[test]
fn openai_sign_in_shows_only_chatgpt_and_api_key() {
    let profile = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
    submit(&mut assistant, "/login", None);
    press(&mut assistant, KeyCode::Enter, None);

    for (width, height) in [(120, 28), (80, 24), (60, 17), (57, 17), (57, 7)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
            .unwrap();

        let image = terminal.backend().to_string();
        let lines: Vec<_> = image.lines().collect();
        let row = |label: &str| lines.iter().position(|line| line.contains(label)).unwrap();
        let first = row("› Sign in");
        let last = row("Use an API key");
        assert!(
            !image.contains("saved") && !image.contains("OPENAI_API_KEY"),
            "{image}"
        );
        assert_eq!(last, first + 1);

        assert_eq!(first, row("Choose a sign-in method") + 2);
        assert_eq!(row("│  ───"), last + 1);
        assert_eq!(row("Enter  Select"), last + 2);
        assert_eq!(row("└"), last + 3);
        assert!(lines[first].contains("│   › Sign in"), "{image}");

        let padding = Position::new(width / 2, (last + 1) as u16);
        let click = mouse_at(padding, MouseEventKind::Down(MouseButton::Left));
        assert!(assistant.handle_provider_dialog(Event::Mouse(click)));
        assert!(render_dialog(&assistant).contains("› Sign in"));
    }

    control(&mut assistant, 'p');
    assert!(render_dialog(&assistant).contains("› Sign in with ChatGPT"));
    control(&mut assistant, 'n');
    control(&mut assistant, 'n');
    assert!(render_dialog(&assistant).contains("› Use an API key"));

    for (width, height) in [(54, 5), (48, 6), (48, 4)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
            .unwrap();

        let image = terminal.backend().to_string();
        assert!(image.contains("› Use an API key"), "{image}");
        assert!(image.contains("Sign in with ChatGPT"), "{image}");
    }

    press(&mut assistant, KeyCode::Enter, None);
    assert!(render_dialog(&assistant).contains("Enter an API key"));
}

#[test]
fn the_provider_scrollbar_consumes_clicks_without_starting_sign_in() {
    let profile = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
    submit(&mut assistant, "/login", None);

    let screen = Rect::new(0, 0, 64, 4);
    let mut terminal = Terminal::new(TestBackend::new(screen.width, screen.height)).unwrap();
    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    let track = scrollbar_point(&terminal, "▕");
    let click = mouse_at(track, MouseEventKind::Down(MouseButton::Left));
    assert!(assistant.handle_provider_dialog(Event::Mouse(click)));

    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    let image = terminal.backend().to_string();
    assert!(image.contains("Choose a provider"), "{image}");
    assert!(!image.contains("Enter an API key"), "{image}");
    assert_eq!(terminal.backend().buffer()[track].symbol(), "▐");

    let mut tall_terminal = Terminal::new(TestBackend::new(64, 16)).unwrap();
    tall_terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    let image = tall_terminal.backend().to_string();
    assert!(!image.contains(['▐', '▕']), "{image}");
}

#[test]
fn a_compact_slash_list_reserves_its_track_and_accepts_the_wheel() {
    let mut assistant = Assistant::default();
    type_text(&mut assistant, "/", None);

    let chat = Rect::new(0, 0, 45, 3);
    let mut terminal = Terminal::new(TestBackend::new(chat.width, chat.height)).unwrap();
    terminal
        .draw(|frame| assistant.draw_command_suggestions(frame, chat))
        .unwrap();
    let track = scrollbar_point(&terminal, "▕");
    assert!(assistant.handle_command_mouse(mouse_at(track, MouseEventKind::ScrollDown)));
    terminal
        .draw(|frame| assistant.draw_command_suggestions(frame, chat))
        .unwrap();
    let scrolled = terminal.backend().to_string();
    assert!(scrolled.contains("/logout"));
    assert!(!scrolled.contains("› /logout"));
    assert_eq!(
        assistant.suggestions.selected("/").unwrap().name(),
        "/login"
    );

    press(&mut assistant, KeyCode::Down, None);
    terminal
        .draw(|frame| assistant.draw_command_suggestions(frame, chat))
        .unwrap();
    assert!(terminal.backend().to_string().contains("› /logout"));

    assert!(
        assistant.handle_command_mouse(mouse_at(track, MouseEventKind::Down(MouseButton::Left)))
    );
    terminal
        .draw(|frame| assistant.draw_command_suggestions(frame, chat))
        .unwrap();
    assert_eq!(terminal.backend().buffer()[track].symbol(), "▐");
    assert!(terminal.backend().to_string().contains("/model"));
}

fn scrollbar_point(terminal: &Terminal<TestBackend>, glyph: &str) -> Position {
    let buffer = terminal.backend().buffer();
    buffer
        .area
        .positions()
        .find(|&position| buffer[position].symbol() == glyph)
        .unwrap()
}

fn mouse_at(position: Position, kind: MouseEventKind) -> MouseEvent {
    MouseEvent {
        kind,
        column: position.x,
        row: position.y,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn control_navigation_clamps_model_selection_and_enter_persists_it() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let models = crate::assistant::provider_api::codex_models();
    Profile::new(Provider::Codex, &models[0])
        .stage(&path)
        .unwrap()
        .persist(&path)
        .unwrap();
    let mut assistant = Assistant::with_profile(path.clone());
    assistant.usage.tokens = Some(12400);
    submit(&mut assistant, "/model", None);

    control(&mut assistant, 'p');
    assert!(render_dialog(&assistant).contains("› GPT-6.3 Astra"));
    for _ in &models {
        control(&mut assistant, 'n');
    }
    assert!(render_dialog(&assistant).contains("› GPT-5.6 Luna"));

    control(&mut assistant, 'p');
    assert!(render_dialog(&assistant).contains("› GPT-6 Luna"));
    press(&mut assistant, KeyCode::Enter, None);
    wait_for(
        &mut assistant,
        |assistant| !assistant.provider_dialog_open(),
        "model chooser to close after saving",
    );
    assert_eq!(assistant.usage.tokens, None);
    assert_eq!(assistant.model_label(), "GPT-6 Luna");
    assert_eq!(Profile::load(&path).unwrap().model, "gpt-6-luna");
}

#[test]
fn one_row_model_picker_keeps_the_selected_choice_visible() {
    let profile = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
    submit(&mut assistant, "/model", None);

    let mut terminal = Terminal::new(TestBackend::new(36, 1)).unwrap();
    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();

    let screen = terminal.backend().to_string();
    assert!(screen.contains("› GPT-6.3 Astra"), "{screen}");
}

#[test]
fn scrolling_the_inline_picker_keeps_enter_on_a_visible_choice() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let mut assistant = Assistant::with_profile(path.clone());
    submit(&mut assistant, "/model", None);

    let chat = Rect::new(40, 2, 22, 6);
    let mut terminal = Terminal::new(TestBackend::new(64, 10)).unwrap();
    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, chat))
        .unwrap();

    let wheel = mouse_at(
        Position::new(chat.x + 1, chat.y + 1),
        MouseEventKind::ScrollDown,
    );
    assert!(assistant.handle_provider_dialog(Event::Mouse(wheel)));
    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, chat))
        .unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("› GPT-6.2 Sol"), "{screen}");
    assert!(screen.contains("GPT-6.3 Astra"), "{screen}");

    press(&mut assistant, KeyCode::Enter, None);
    wait_for(
        &mut assistant,
        |assistant| !assistant.provider_dialog_open(),
        "scrolled selection to save",
    );
    assert_eq!(Profile::load(&path).unwrap().model, "gpt-6.2-sol");
}

#[test]
fn a_failed_model_save_keeps_the_choice_and_recovery_visible() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let mut assistant = Assistant::with_profile(path.clone());
    submit(&mut assistant, "/model", None);
    press(&mut assistant, KeyCode::Down, None);

    // Another window changed the profile while this picker was open.
    Profile::new(Provider::Codex, "gpt-6-luna")
        .stage(&path)
        .unwrap()
        .persist(&path)
        .unwrap();
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "changed in another window");

    let mut terminal = Terminal::new(TestBackend::new(22, 10)).unwrap();
    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("› GPT-6.2 Sol"), "{screen}");
    assert!(screen.contains("/login"), "{screen}");
    assert!(screen.contains("reconnect."), "{screen}");
}

#[test]
fn openai_new_key_login_sends_grounded_questions_and_can_be_reused_after_restart() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let store = Arc::new(MemoryStore::default());
    let catalog = json!({
        "data": [
            {"id": "unlisted"},
            {"id": "gpt-6.2-sol"},
            {"id": OPENAI_MODEL}
        ]
    });
    let (endpoint, requests) = http_fixture(vec![
        json_response(200, catalog.clone()),
        reply(Provider::OpenAi),
        json_response(200, catalog.clone()),
        json_response(200, catalog),
    ]);
    let mut assistant = local(&path, &endpoint, &store);

    submit(&mut assistant, "/login", None);
    press(&mut assistant, KeyCode::Enter, None);
    press(&mut assistant, KeyCode::Down, None);
    press(&mut assistant, KeyCode::Enter, None);
    type_text(&mut assistant, OPENAI_KEY, None);
    let dialog = render_dialog(&assistant);
    assert!(dialog.contains("Enter an API key"));
    assert!(dialog.contains(&"*".repeat(OPENAI_KEY.len())));
    assert!(!dialog.contains(OPENAI_KEY));

    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, &format!("› {OPENAI_LABEL}"));
    assert!(!render_dialog(&assistant).contains("unlisted"));
    assert!(!path.exists());
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "Connected to OpenAI API");
    assert_eq!(Profile::load(&path).unwrap().key_source, KeySource::Saved);
    assert!(!std::fs::read_to_string(&path).unwrap().contains(OPENAI_KEY));
    assert_eq!(assistant.model_label(), OPENAI_LABEL);
    press(&mut assistant, KeyCode::Esc, None);

    ask_about_paper(&mut assistant);
    let catalog = requests.recv_timeout(DEADLINE).unwrap();
    assert!(catalog.headers.starts_with("get /models "));
    assert!(
        catalog
            .headers
            .contains("authorization: bearer openai-fixture-key")
    );
    assert!(!catalog.headers.contains("x-api-key:"));
    let question = requests.recv_timeout(DEADLINE).unwrap();
    assert!(question.headers.starts_with("post /responses "));
    assert_eq!(question.body["model"], OPENAI_MODEL);
    assert_eq!(question.body["store"], false);
    assert!(question.body.get("tools").is_none());

    assert_grounded(question.body["input"].as_str().unwrap());
    assert_chat_instructions(question.body["instructions"].as_str().unwrap());
    assert_eq!(question.body["text"]["format"]["schema"], answer_schema());

    let mut reopened = local(&path, &endpoint, &store);
    assert_eq!(reopened.model_label(), OPENAI_LABEL);
    let revision = Profile::load(&path).unwrap().credential_revision;
    assert!(revision.is_some());
    submit(&mut reopened, "/model", None);
    wait_screen(&mut reopened, &format!("› {OPENAI_LABEL}"));
    press(&mut reopened, KeyCode::Esc, None);
    open_new_openai_key(&mut reopened);
    let empty = render_dialog(&reopened);
    assert!(empty.contains("Enter an API key"));
    assert!(!empty.contains('*'));
    submit(&mut reopened, "replacement-fixture-key", None);
    wait_screen(&mut reopened, &format!("› {OPENAI_LABEL}"));
    press(&mut reopened, KeyCode::Enter, None);
    wait_screen(&mut reopened, "Connected to OpenAI API");
    let replacement = store.get(Provider::OpenAi).unwrap().unwrap();
    assert_eq!(replacement.expose_secret(), b"replacement-fixture-key");
    assert_ne!(Profile::load(&path).unwrap().credential_revision, revision);
    press(&mut reopened, KeyCode::Esc, None);
    submit(&mut reopened, "/logout", None);
    wait_screen(&mut reopened, "Disconnected from the provider");
    assert!(store.get(Provider::OpenAi).unwrap().is_none());
    assert_eq!(
        Profile::load(&path).unwrap().provider,
        Provider::Disconnected
    );
}

#[test]
fn gemini_login_recovers_from_invalid_keys_and_routes_only_to_the_selected_model() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let store = Arc::new(MemoryStore::default());
    let invalid = json!({"error": {
        "message": "private diagnostic",
        "details": [{"reason": "API_KEY_INVALID"}]
    }});
    let first_page = json!({
        "models": [
            {"name": "models/gemini-2.5-pro", "supportedGenerationMethods": ["countTokens"]},
            {"name": "models/unlisted", "supportedGenerationMethods": ["generateContent"]}
        ],
        "nextPageToken": "next"
    });
    let second_page = json!({"models": [{
        "name": format!("models/{GEMINI_MODEL}"),
        "supportedGenerationMethods": ["generateContent"]
    }]});
    let (endpoint, requests) = http_fixture(vec![
        json_response(400, invalid),
        json_response(200, first_page),
        json_response(200, second_page),
        reply(Provider::Gemini),
        reply(Provider::Gemini),
    ]);
    let mut assistant = local(&path, &endpoint, &store);

    submit(&mut assistant, "/login", None);
    for _ in 0..3 {
        press(&mut assistant, KeyCode::Down, None);
    }
    assert!(render_dialog(&assistant).contains("› Google / Gemini"));
    press(&mut assistant, KeyCode::Enter, None);
    assert!(render_dialog(&assistant).contains("Enter an API key"));
    submit(&mut assistant, "rejected-key", None);
    wait_screen(&mut assistant, "invalid or rejected");
    let error = render_dialog(&assistant);
    assert!(!error.contains("private diagnostic"));
    assert!(!error.contains("rejected-key"));
    assert!(!path.exists());
    assert!(store.get(Provider::Gemini).unwrap().is_none());
    let failed = requests.recv_timeout(DEADLINE).unwrap();
    assert!(failed.headers.starts_with("get /models "));

    assert!(assistant.handle_provider_dialog(Event::Paste(GEMINI_KEY.into())));
    assert!(!render_dialog(&assistant).contains(GEMINI_KEY));
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "› Gemini Neon");
    let picker = render_dialog(&assistant);
    assert!(!picker.contains("unlisted"));
    assert!(!picker.contains("Gemini 2.5 Pro"));
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "Connected to Gemini API");
    assert!(!std::fs::read_to_string(&path).unwrap().contains(GEMINI_KEY));

    let mut reopened = local(&path, &endpoint, &store);
    assert_eq!(reopened.model_label(), "Gemini Neon");
    ask_about_paper(&mut reopened);
    ask_about_paper(&mut reopened);

    for route in ["get /models ", "get /models?pagetoken=next "] {
        let catalog = requests.recv_timeout(DEADLINE).unwrap();
        assert!(catalog.headers.starts_with(route));
        assert_gemini_headers(&catalog);
        assert!(catalog.body.is_null());
    }

    for history in 0..=1 {
        let question = requests.recv_timeout(DEADLINE).unwrap();
        assert_gemini_headers(&question);
        let route = format!("post /models/{GEMINI_MODEL}:streamgeneratecontent?alt=sse ");
        assert!(question.headers.starts_with(&route));

        let body = question.body;
        let input = body["contents"][0]["parts"][0]["text"].as_str().unwrap();
        assert_grounded(input);
        let evidence: Value = serde_json::from_str(input).unwrap();
        assert_eq!(
            evidence["earlier_dialogue"].as_array().unwrap().len(),
            history
        );
        let instructions = &body["systemInstruction"]["parts"][0]["text"];
        assert_chat_instructions(instructions.as_str().unwrap());
        assert_eq!(
            body["generationConfig"]["responseJsonSchema"],
            answer_schema()
        );
    }
}

fn assert_gemini_headers(request: &Request) {
    assert!(
        request
            .headers
            .contains(&format!("x-goog-api-key: {GEMINI_KEY}"))
    );
    assert!(!request.headers.contains("authorization:"));
    assert!(!request.headers.contains("x-api-key:"));
    assert!(!request.body.to_string().contains(GEMINI_KEY));
}

#[test]
fn anthropic_environment_profile_prefers_the_saved_key_for_every_page_and_answer() {
    let profile = tempfile::tempdir().unwrap();
    let path = stream_profile(profile.path(), Provider::Anthropic, ANTHROPIC_MODEL);
    let store = Arc::new(MemoryStore::default());
    store.set(Provider::Anthropic, b"saved-claude-key").unwrap();

    let (endpoint, requests) = http_fixture(vec![
        json_response(
            200,
            json!({"data": [{"id": "unlisted"}], "has_more": true, "last_id": "unlisted"}),
        ),
        json_response(
            200,
            json!({
                "data": [
                    {"id": "claude-opus-5-5"},
                    {"id": ANTHROPIC_MODEL}
                ],
                "has_more": false
            }),
        ),
        reply(Provider::Anthropic),
    ]);
    let mut assistant = local(&path, &endpoint, &store);

    submit(&mut assistant, "/model", None);
    wait_screen(&mut assistant, &format!("› {ANTHROPIC_LABEL}"));
    press(&mut assistant, KeyCode::Enter, None);
    wait_for(
        &mut assistant,
        |app| !app.provider_dialog_open(),
        "model selection",
    );
    assert_eq!(assistant.model_label(), ANTHROPIC_LABEL);
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("saved-claude-key")
    );

    ask_about_paper(&mut assistant);
    let first = requests.recv_timeout(DEADLINE).unwrap();
    assert!(first.headers.starts_with("get /models?limit=1000 "));
    let second = requests.recv_timeout(DEADLINE).unwrap();
    assert!(second.headers.contains("after_id=unlisted"));
    let question = requests.recv_timeout(DEADLINE).unwrap();
    assert!(question.headers.starts_with("post /messages "));
    assert_eq!(question.body["model"], ANTHROPIC_MODEL);
    assert!(question.body.get("tools").is_none());

    let system = question.body["system"].as_str().unwrap();
    assert_grounded(question.body["messages"][0]["content"].as_str().unwrap());
    assert_chat_instructions(system);
    assert!(system.ends_with(&answer_schema().to_string()));

    for request in [first, second, question] {
        assert!(request.headers.contains("x-api-key: saved-claude-key"));
        assert!(request.headers.contains("anthropic-version: 2023-06-01"));
        assert!(!request.headers.contains("authorization:"));
    }

    submit(&mut assistant, "/logout", None);
    wait_screen(&mut assistant, "Disconnected from the provider");
    assert!(store.get(Provider::Anthropic).unwrap().is_none());
}

#[test]
fn empty_model_picker_aligns_wrapped_feedback_and_keeps_the_status_separate() {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::OpenAi, OPENAI_MODEL);
    let (endpoint, _requests) = http_fixture(vec![json_response(200, json!({"data": []}))]);
    let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));

    submit(&mut assistant, "/model", None);
    wait_screen(&mut assistant, "No supported models");

    for height in [12, 6, 4] {
        let mut terminal = Terminal::new(TestBackend::new(36, height)).unwrap();
        terminal
            .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
            .unwrap();

        let screen = terminal.backend().to_string();
        let lines: Vec<_> = screen.lines().collect();
        let row = |text: &str| {
            lines
                .iter()
                .position(|line| line.contains(text))
                .unwrap_or_else(|| panic!("{screen}"))
        };
        let first = row("No supported");
        let last = row("account.");
        assert_eq!(last, first + 1, "{screen}");
        assert!(screen.contains("Choose a model"), "{screen}");
        if height >= 6 {
            let status = row(OPENAI_LABEL);
            assert!(last < status, "{screen}");
            let title = row("Choose a model");
            let gap = usize::from(height >= 7);
            assert!(screen.contains('┌'), "{screen}");
            assert_eq!(first, title + 1 + gap, "{screen}");
            assert_eq!(row("Enter  Retry"), last + 1 + gap, "{screen}");
            assert_eq!(status, last + 3 + gap, "{screen}");
            assert_eq!(lines[first].find("No"), lines[last].find("for"), "{screen}");
        }
    }
}

#[test]
fn a_restricted_catalog_keeps_the_saved_model_selected() {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::Anthropic, "claude-sonnet-5-5");
    let catalog = json!({
        "data": [
            {"id": "claude-haiku-5-5"},
            {"id": "claude-sonnet-5-5"},
            {"id": "claude-opus-5-5"}
        ],
        "has_more": false
    });
    let (endpoint, _requests) = http_fixture(vec![json_response(200, catalog)]);
    let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));

    submit(&mut assistant, "/model", None);
    wait_screen(&mut assistant, "› Claude Sonnet 5.5");
    let dialog = render_dialog(&assistant);
    assert!(dialog.contains("Claude Opus 5.5"));
    assert!(dialog.contains("Claude Haiku 5.5"));
    assert!(!dialog.contains("Fable"));

    press(&mut assistant, KeyCode::Esc, None);
    assert_eq!(Profile::load(&path).unwrap().model, "claude-sonnet-5-5");
}

#[test]
fn findings_send_the_saved_api_id_instead_of_the_display_name() {
    for (provider, model) in [
        (Provider::OpenAi, OPENAI_MODEL),
        (Provider::Anthropic, ANTHROPIC_MODEL),
        (Provider::OpenAi, "gpt-6.1-sol"),
        (Provider::Anthropic, "claude-fable-5-1"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = stream_profile(directory.path(), provider, model);
        let (endpoint, requests) = http_fixture(vec![reply(provider)]);
        let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));

        let prompt = AssistantPrompt {
            kind: PromptKind::Findings,
            instructions: "Summarize the findings.".into(),
            input: "The peak is 500 nanometers.".into(),
            supplied_pages: vec![1],
        };
        let _job = assistant
            .start_findings(std::future::ready(Ok(prompt)))
            .unwrap();

        let request = requests.recv_timeout(DEADLINE).unwrap();
        assert_eq!(request.body["model"], model);
    }
}

#[test]
fn failed_catalog_login_is_redacted_and_preserves_the_active_profile() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let store = Arc::new(MemoryStore::default());
    let (endpoint, _) = http_fixture(vec![json_response(
        401,
        json!({"error": "secret-from-provider"}),
    )]);
    let mut assistant = local(&path, &endpoint, &store);

    submit(&mut assistant, "/login", None);
    press(&mut assistant, KeyCode::Enter, None);
    press(&mut assistant, KeyCode::Down, None);
    press(&mut assistant, KeyCode::Enter, None);
    submit(&mut assistant, OPENAI_KEY, None);
    wait_screen(&mut assistant, "invalid or rejected");

    let dialog = render_dialog(&assistant);
    assert!(!dialog.contains("secret-from-provider"));
    assert!(!dialog.contains(OPENAI_KEY));
    assert_eq!(assistant.model_label(), OPENAI_LABEL);
    assert!(!path.exists());
    assert!(store.get(Provider::OpenAi).unwrap().is_none());
}

#[test]
fn reconnecting_to_the_same_provider_keeps_the_transcript_and_starts_fresh_context() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let store = Arc::new(MemoryStore::default());
    let catalog = json!({"data": [{"id": OPENAI_MODEL}]});
    let (endpoint, requests) = http_fixture(vec![
        json_response(200, catalog.clone()),
        reply(Provider::OpenAi),
        json_response(200, catalog),
        reply(Provider::OpenAi),
    ]);
    let mut assistant = local(&path, &endpoint, &store);

    connect_new_openai_key(&mut assistant, OPENAI_KEY);
    ask_about_paper(&mut assistant);
    assert_eq!(assistant.usage.tokens, Some(12400));
    connect_new_openai_key(&mut assistant, "replacement-fixture-key");
    assert_eq!(assistant.usage.tokens, None);
    ask_about_paper(&mut assistant);

    let requests: Vec<_> = (0..4)
        .map(|_| requests.recv_timeout(DEADLINE).unwrap())
        .collect();
    let second_question = &requests[3];
    let evidence: Value =
        serde_json::from_str(second_question.body["input"].as_str().unwrap()).unwrap();
    assert!(evidence["earlier_dialogue"].as_array().unwrap().is_empty());
    assert_eq!(assistant.turns().len(), 2);
    assert!(
        second_question
            .headers
            .contains("authorization: bearer replacement-fixture-key")
    );
}

#[test]
fn a_replaced_saved_key_cannot_be_used_by_a_stale_window() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let store = Arc::new(MemoryStore::default());
    let catalog = json!({"data": [{"id": OPENAI_MODEL}]});
    let (endpoint, _) = http_fixture(vec![
        json_response(200, catalog.clone()),
        json_response(200, catalog),
    ]);

    let mut first = local(&path, &endpoint, &store);
    connect_new_openai_key(&mut first, OPENAI_KEY);
    let mut other = local(&path, &endpoint, &store);
    connect_new_openai_key(&mut other, "replacement-fixture-key");

    submit_paper_question(&mut first);
    wait_for(
        &mut first,
        |assistant| {
            assistant
                .notice()
                .is_some_and(|notice| notice.to_string().contains("changed in another window"))
        },
        "stale provider error",
    );
    assert!(first.turns().is_empty());
}

#[test]
fn saved_profile_without_a_stored_key_uses_the_environment_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let profile = Profile::new(Provider::OpenAi, OPENAI_MODEL);
    profile.stage(&path).unwrap().persist(&path).unwrap();

    let store = Arc::new(MemoryStore::default());
    let catalog = json!({"data": [{"id": OPENAI_MODEL}]});
    let (endpoint, requests) =
        http_fixture(vec![json_response(200, catalog), reply(Provider::OpenAi)]);

    let mut assistant = local(&path, &endpoint, &store);
    submit(&mut assistant, "/model", None);
    wait_screen(&mut assistant, &format!("› {OPENAI_LABEL}"));
    press(&mut assistant, KeyCode::Esc, None);

    let mut reopened = local(&path, &endpoint, &store);
    ask_about_paper(&mut reopened);

    for _ in 0..2 {
        let request = requests.recv_timeout(DEADLINE).unwrap();
        assert!(
            request
                .headers
                .contains("authorization: bearer openai-fixture-key")
        );
    }
    assert!(store.get(Provider::OpenAi).unwrap().is_none());
    assert_eq!(Profile::load(&path).unwrap(), profile);
}

#[test]
fn a_rejected_saved_key_never_retries_with_the_environment() {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::OpenAi, OPENAI_MODEL);
    let store = Arc::new(MemoryStore::default());
    store.set(Provider::OpenAi, b"rejected-saved-key").unwrap();

    let (endpoint, requests, remaining) = observed_http_fixture(vec![json_response(
        401,
        json!({"error": "rejected-saved-key"}),
    )]);
    let mut assistant = local(&path, &endpoint, &store);
    submit_paper_question(&mut assistant);
    wait_for(
        &mut assistant,
        |app| !app.is_pending(),
        "credential rejection",
    );

    let request = requests.recv_timeout(DEADLINE).unwrap();
    assert!(
        request
            .headers
            .contains("authorization: bearer rejected-saved-key")
    );
    assert_no_extra_connection(&remaining);
    assert!(assistant.turns().is_empty());
    let message = assistant.notice().unwrap().to_string();
    assert!(message.contains("invalid or rejected"));
    assert!(!message.contains("rejected-saved-key"));
}

#[test]
fn missing_and_locked_credentials_block_discovery_until_recovery() {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::OpenAi, OPENAI_MODEL);
    let store = Arc::new(MemoryStore::default());
    let (endpoint, _, remaining) = observed_http_fixture(Vec::new());
    let mut assistant = local(&path, &endpoint, &store);
    assistant.providers.backends.environment = |_| None;

    submit(&mut assistant, "/model", None);
    wait_screen(&mut assistant, "No API key found");
    assert!(render_dialog(&assistant).contains("/login"));
    press(&mut assistant, KeyCode::Esc, None);

    store.set(Provider::OpenAi, b"invalid key").unwrap();
    let mut invalid = local(&path, &endpoint, &store);
    submit(&mut invalid, "/model", None);
    wait_screen(&mut invalid, "invalid or rejected");
    assert!(!render_dialog(&invalid).contains("invalid key"));
    store.delete(Provider::OpenAi).unwrap();

    let mut reopened = local(&path, &endpoint, &store);
    reopened.providers.backends.store = Arc::new(LockedStore);
    submit(&mut reopened, "/model", None);
    wait_screen(&mut reopened, "credential store");
    assert_no_extra_connection(&remaining);

    let catalog = json!({"data": [{"id": OPENAI_MODEL}]});
    let (endpoint, _requests) = http_fixture(vec![json_response(200, catalog)]);
    reopened.providers.backends.api = ApiProviders::for_fixture(endpoint);
    reopened.providers.backends.store = store;
    press(&mut reopened, KeyCode::Enter, None);
    wait_screen(&mut reopened, &format!("› {OPENAI_LABEL}"));
}

#[test]
fn cancelling_after_discovery_keeps_the_previous_key_and_profile() {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::OpenAi, OPENAI_MODEL);
    let previous = Profile::load(&path).unwrap();
    let store = Arc::new(MemoryStore::default());
    store.set(Provider::OpenAi, b"original-key").unwrap();

    let catalog = json!({"data": [{"id": OPENAI_MODEL}]});
    let (endpoint, requests) = http_fixture(vec![json_response(200, catalog)]);
    let mut assistant = local(&path, &endpoint, &store);
    open_new_openai_key(&mut assistant);
    assert!(assistant.handle_provider_dialog(Event::Paste("candidate-key".into())));
    assert!(!render_dialog(&assistant).contains("candidate-key"));
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, &format!("› {OPENAI_LABEL}"));
    press(&mut assistant, KeyCode::Esc, None);

    let request = requests.recv_timeout(DEADLINE).unwrap();
    assert!(
        request
            .headers
            .contains("authorization: bearer candidate-key")
    );
    assert_eq!(Profile::load(&path).unwrap(), previous);
    let saved = store.get(Provider::OpenAi).unwrap().unwrap();
    assert_eq!(saved.expose_secret(), b"original-key");
}

#[test]
fn a_stale_environment_key_window_cannot_send_after_a_profile_disconnect() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let mut profile = Profile::new(Provider::OpenAi, OPENAI_MODEL);
    profile.key_source = KeySource::Environment;
    profile.stage(&path).unwrap().persist(&path).unwrap();

    let store = Arc::new(MemoryStore::default());
    let (endpoint, requests) = http_fixture(vec![reply(Provider::OpenAi), reply(Provider::OpenAi)]);
    let mut first = local(&path, &endpoint, &store);
    ask_about_paper(&mut first);
    ask_about_paper(&mut first);

    let _first_request = requests.recv_timeout(DEADLINE).unwrap();
    let follow_up = requests.recv_timeout(DEADLINE).unwrap();
    let evidence: Value = serde_json::from_str(follow_up.body["input"].as_str().unwrap()).unwrap();
    assert_eq!(evidence["earlier_dialogue"].as_array().unwrap().len(), 1);

    let mut other = local(&path, &endpoint, &store);
    submit(&mut other, "/logout", None);
    wait_screen(&mut other, "Disconnected from the provider");

    submit_paper_question(&mut first);
    wait_for(
        &mut first,
        |assistant| !assistant.is_pending(),
        "request completion",
    );
    assert!(matches!(
        first.notice(),
        Some(super::Notice::Failed(
            AssistantError::ProviderPreferencesChanged
        ))
    ));
    assert_eq!(first.turns().len(), 2);
}

#[cfg(unix)]
#[test]
fn a_codex_browser_login_in_another_profile_cannot_carry_earlier_dialogue() {
    use std::fs;

    use crate::assistant::Codex;

    let directory = tempfile::tempdir().unwrap();
    let auth = directory.path().join("account");
    fs::write(&auth, "A").unwrap();

    let script = directory.path().join("codex.sh");
    fs::write(
        &script,
        r#"
fixture=$(/usr/bin/dirname "$0")
if [ "$1" = login ]; then
    if [ "$2" = status ]; then
        if [ -f "$fixture/pause-status" ] && [ ! -f "$fixture/status-waiting" ]; then
            /usr/bin/touch "$fixture/status-waiting"
            while [ -f "$fixture/pause-status" ]; do
                /bin/sleep 0.01
            done
        fi
        printf 'Logged in using ChatGPT\n' >&2
    else
        printf B > "$fixture/account"
    fi
    exit 0
fi
exec python3 "$fixture/codex_app_server.py"
"#,
    )
    .unwrap();

    fs::write(
        directory.path().join("codex_app_server.py"),
        include_str!("../../tests/fixtures/assistant/codex_app_server.py"),
    )
    .unwrap();

    let codex = Codex::for_test_script(script, DEADLINE);

    let path_a = directory.path().join("profile-a").join("provider.json");
    let mut first = Assistant::with_profile(path_a.clone());
    first.providers.backends.codex = codex.clone();
    ask_about_paper(&mut first);
    assert!(directory.path().join("prompt-A").exists());

    let path_b = directory.path().join("profile-b").join("provider.json");
    let mut other = Assistant::with_profile(path_b);
    other.providers.backends.codex = codex.clone();
    connect_codex_in_browser(&mut other, None);

    ask_about_paper(&mut first);
    let input = fs::read_to_string(directory.path().join("prompt-B")).unwrap();
    let thread = fs::read_to_string(directory.path().join("thread")).unwrap();
    let thread: Value = serde_json::from_str(&thread).unwrap();

    assert_grounded(&input);
    assert_chat_instructions(thread["baseInstructions"].as_str().unwrap());

    let evidence: Value = serde_json::from_str(&input).unwrap();
    assert!(evidence["earlier_dialogue"].as_array().unwrap().is_empty());
    assert_eq!(first.turns().len(), 2);

    let gate = directory.path().join("pause-status");
    let waiting = directory.path().join("status-waiting");
    fs::File::create(&gate).unwrap();

    let prompt_b = directory.path().join("prompt-B");
    fs::remove_file(&prompt_b).unwrap();
    submit_paper_question(&mut first);
    wait_for(&mut first, |_| waiting.exists(), "paused CLI login status");

    let mut same_profile = Assistant::with_profile(path_a);
    same_profile.providers.backends.codex = codex;
    connect_codex_in_browser(&mut same_profile, None);
    fs::remove_file(gate).unwrap();

    wait_for(
        &mut first,
        |assistant| !assistant.is_pending(),
        "request completion",
    );
    assert!(matches!(
        first.notice(),
        Some(super::Notice::Failed(
            AssistantError::ProviderPreferencesChanged
        ))
    ));
    assert!(!prompt_b.exists());
}

#[cfg(unix)]
fn connect_codex_in_browser(assistant: &mut Assistant, paper: Option<PaperEvidence<'_>>) {
    submit(assistant, "/login", paper);
    press(assistant, KeyCode::Enter, None);
    press(assistant, KeyCode::Enter, None);
    wait_screen(assistant, "Connected to ChatGPT / Codex");
}

#[test]
fn a_held_profile_lock_returns_control_without_waiting_for_its_owner() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let mut assistant = Assistant::with_profile(path.clone());
    let lock = std::fs::File::create(directory.path().join("provider.lock")).unwrap();
    lock.lock().unwrap();

    submit(&mut assistant, "/logout", None);
    wait_screen(&mut assistant, "Provider preferences are busy");

    assert!(!path.exists());
    drop(assistant);
    drop(lock);
}

#[test]
fn an_interrupted_saved_key_update_requires_reconnect_before_sending_a_question() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("provider.json");
    let marker = path.with_file_name("provider-key-update");
    let store = Arc::new(MemoryStore::default());
    let catalog = json!({"data": [{"id": OPENAI_MODEL}]});
    let (endpoint, _) = http_fixture(vec![
        json_response(200, catalog.clone()),
        json_response(200, catalog),
    ]);
    let mut assistant = local(&path, &endpoint, &store);
    connect_new_openai_key(&mut assistant, OPENAI_KEY);

    std::fs::File::create(&marker).unwrap();
    store
        .set(Provider::OpenAi, b"replacement-fixture-key")
        .unwrap();
    submit_paper_question(&mut assistant);
    wait_for(
        &mut assistant,
        |assistant| {
            assistant
                .notice()
                .is_some_and(|notice| notice.to_string().contains("update was interrupted"))
        },
        "interrupted key update error",
    );
    assert!(assistant.turns().is_empty());

    connect_new_openai_key(&mut assistant, "replacement-fixture-key");
    assert!(!marker.exists());
}

#[test]
fn api_key_entry_shows_only_the_prompt_until_input_is_invalid() {
    let profile = tempfile::tempdir().unwrap();
    let provider_rows = [
        "OpenAI / ChatGPT",
        "Anthropic / Claude",
        "Ollama (local)",
        "Google / Gemini",
        "DeepSeek API",
    ];

    for (index, provider) in provider_rows.into_iter().enumerate() {
        if provider == "Ollama (local)" {
            continue;
        }

        let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
        if provider == "OpenAI / ChatGPT" {
            open_new_openai_key(&mut assistant);
        } else {
            submit(&mut assistant, "/login", None);
            for _ in 0..index {
                press(&mut assistant, KeyCode::Down, None);
            }
            assert!(render_dialog(&assistant).contains(&format!("› {provider}")));
            press(&mut assistant, KeyCode::Enter, None);
        }

        let idle = render_dialog(&assistant);
        assert!(idle.contains("Enter an API key"), "{provider}: {idle}");
        assert!(idle.contains("Enter  Continue"), "{idle}");
        let visible_body: Vec<_> = idle
            .lines()
            .take_while(|line| !line.contains("────") || line.contains('┌'))
            .filter_map(|line| {
                let (_, after_left_border) = line.split_once('│')?;
                let (body, _) = after_left_border.split_once('│')?;

                Some(body.trim())
            })
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(visible_body, ["›"], "{provider}: {idle}");

        assert!(assistant.handle_provider_dialog(Event::Paste("fixture\nsecret".into())));
        let invalid = render_dialog(&assistant);
        assert!(
            invalid.contains("Enter an API key"),
            "{provider}: {invalid}"
        );
        assert!(
            invalid.contains("No spaces or line breaks."),
            "{provider}: {invalid}"
        );
        assert!(
            invalid.contains("Press Backspace to type again."),
            "{provider}: {invalid}"
        );
        assert!(!invalid.contains("fixture"), "{provider}: {invalid}");
        assert!(!invalid.contains("secret"), "{provider}: {invalid}");
    }
}

#[test]
fn typed_key_errors_block_fragments_until_backspace() {
    let profile = tempfile::tempdir().unwrap();
    for (input, reason) in [
        ("a b".to_owned(), "No spaces or line breaks."),
        (
            "x".repeat(MAX_API_KEY_BYTES + 1),
            "The API key is too long.",
        ),
    ] {
        let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
        open_new_openai_key(&mut assistant);

        type_text(&mut assistant, &input, None);
        let rejected = render_dialog(&assistant);
        assert!(rejected.contains(reason));
        assert!(rejected.contains("Press Backspace to type again."));
        assert!(!rejected.contains('*'));

        type_text(&mut assistant, "tail", None);
        assert_eq!(render_dialog(&assistant), rejected);

        press(&mut assistant, KeyCode::Backspace, None);
        type_text(&mut assistant, "ok", None);
        let recovered = render_dialog(&assistant);
        assert!(recovered.contains("**"));
        assert!(!recovered.contains(reason));
    }
}

fn open_new_openai_key(assistant: &mut Assistant) {
    submit(assistant, "/login", None);
    press(assistant, KeyCode::Enter, None);
    press(assistant, KeyCode::Down, None);
    press(assistant, KeyCode::Enter, None);
}

fn connect_new_openai_key(assistant: &mut Assistant, key: &str) {
    open_new_openai_key(assistant);
    submit(assistant, key, None);
    wait_screen(assistant, &format!("› {OPENAI_LABEL}"));
    press(assistant, KeyCode::Enter, None);
    wait_screen(assistant, "Connected to OpenAI API");
    press(assistant, KeyCode::Esc, None);
}

fn local(path: &std::path::Path, base: &str, store: &Arc<MemoryStore>) -> Assistant {
    let mut assistant = Assistant::with_profile(path.to_owned());
    assistant.providers.backends.api = ApiProviders::for_fixture(base.into());
    assistant.providers.backends.store = store.clone();
    assistant.providers.backends.environment = |variable| match variable {
        "ANTHROPIC_API_KEY" => Some(ANTHROPIC_KEY.into()),
        "DEEPSEEK_API_KEY" => Some(deepseek::KEY.into()),
        "GEMINI_API_KEY" => Some(GEMINI_KEY.into()),
        "OPENAI_API_KEY" => Some(OPENAI_KEY.into()),
        _ => None,
    };

    assistant
}

fn press(assistant: &mut Assistant, code: KeyCode, paper: Option<PaperEvidence<'_>>) {
    if code == KeyCode::Enter {
        render_dialog(assistant);
    }
    let key = KeyEvent::from(code);
    if !assistant.handle_provider_dialog(Event::Key(key)) {
        assert!(assistant.handle_key(key, paper));
    }
}

fn control(assistant: &mut Assistant, character: char) {
    let key = KeyEvent::new(KeyCode::Char(character), KeyModifiers::CONTROL);
    if !assistant.handle_provider_dialog(Event::Key(key)) {
        assert!(assistant.handle_key(key, None));
    }
}

fn type_text(assistant: &mut Assistant, text: &str, paper: Option<PaperEvidence<'_>>) {
    for character in text.chars() {
        press(assistant, KeyCode::Char(character), paper);
    }
}

fn submit(assistant: &mut Assistant, text: &str, paper: Option<PaperEvidence<'_>>) {
    type_text(assistant, text, paper);
    press(assistant, KeyCode::Enter, paper);
}

fn render_dialog(assistant: &Assistant) -> String {
    let mut terminal = Terminal::new(TestBackend::new(SCREEN.width, SCREEN.height)).unwrap();
    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    terminal.backend().to_string()
}

fn render_suggestions(assistant: &Assistant) -> String {
    let mut terminal = Terminal::new(TestBackend::new(SCREEN.width, SCREEN.height)).unwrap();
    terminal
        .draw(|frame| assistant.draw_command_suggestions(frame, SCREEN))
        .unwrap();
    terminal.backend().to_string()
}

fn wait_screen(assistant: &mut Assistant, expected: &str) {
    wait_for(
        assistant,
        |assistant| render_dialog(assistant).contains(expected),
        expected,
    );
}

fn wait_for(assistant: &mut Assistant, ready: impl Fn(&Assistant) -> bool, description: &str) {
    let started = Instant::now();
    while !ready(assistant) {
        assert!(
            started.elapsed() < DEADLINE,
            "Waiting for {description}: {}",
            render_dialog(assistant)
        );
        assistant.poll();
        thread::sleep(Duration::from_millis(5));
    }
}

fn ask_about_paper(assistant: &mut Assistant) {
    let previous_turns = assistant
        .conversations
        .values()
        .map(|conversation| conversation.turns.len())
        .sum::<usize>();
    submit_paper_question(assistant);
    wait_for(
        assistant,
        |assistant| assistant.turns().len() > previous_turns,
        "grounded answer",
    );

    let turn = assistant.turns().last().unwrap();
    assert!(turn.answer.contains("500 nanometers"));
    assert_eq!(turn.cited_pages, vec![1]);
}

fn submit_paper_question(assistant: &mut Assistant) {
    let id = PaperId::new("2611.01234", 2.try_into().unwrap());
    let pages = vec!["The measured spectrum peaks at 500 nanometers.".into()];
    let paper = PaperEvidence {
        id: &id,
        title: "Fixture spectrum",
        current_page: 1,
        pages: &pages,
    };
    submit(assistant, "What peak did they measure?", Some(paper));
}

fn assert_chat_instructions(instructions: &str) {
    assert!(instructions.contains("Answer the question directly"));
    assert!(instructions.contains("narrow terminal pane"));
}

fn assert_grounded(input: &str) {
    let evidence: Value = serde_json::from_str(input).unwrap();
    assert_eq!(evidence["paper_version"], "2611.01234v2");
    assert_eq!(evidence["excerpts"][0]["pdf_page"], 1);
    assert_eq!(evidence["question"], "What peak did they measure?");
}

#[test]
fn native_http_streams_show_text_while_the_completion_is_held() {
    for (provider, model, waiting) in [
        (Provider::Gemini, GEMINI_MODEL, "Waiting for Gemini"),
        (Provider::OpenAi, OPENAI_MODEL, "Waiting for OpenAI"),
        (Provider::Anthropic, ANTHROPIC_MODEL, "Waiting for Claude"),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let path = stream_profile(profile.path(), provider, model);

        let (initial, terminal) = reply_events(provider, 1);
        let (release, response) = held_stream(initial, terminal);
        let (endpoint, requests) = http_fixture(vec![response]);
        let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));
        submit_paper_question(&mut assistant);

        let pending = assistant.pending_reply().unwrap();
        assert!(pending.activity_label(40).contains(waiting));

        let request = requests.recv_timeout(DEADLINE).unwrap();
        if provider == Provider::Gemini {
            assert!(request.headers.contains(":streamgeneratecontent?alt=sse "));
        } else {
            assert_eq!(request.body["stream"], true, "{provider:?}");
        }

        assert_eq!(await_partial(&mut assistant), "The peak is 500");
        assert!(assistant.is_pending());
        assert!(assistant.turns().is_empty());

        let mut terminal = Terminal::new(TestBackend::new(SCREEN.width, SCREEN.height)).unwrap();
        terminal
            .draw(|frame| {
                assistant.draw(
                    frame,
                    SCREEN,
                    Some(1),
                    true,
                    ratatui::style::Color::Blue,
                    ratatui::style::Color::Gray,
                );
            })
            .unwrap();
        let screen = terminal.backend().to_string();
        assert!(
            screen.contains("The peak is 500") && screen.contains("Writing "),
            "{screen}"
        );
        assert!(!screen.contains("12.4K"));
        assert!(!screen.contains("[PDF p. 1]"), "{screen}");

        release.send(()).unwrap();
        wait_for(
            &mut assistant,
            |assistant| !assistant.is_pending(),
            "native completion",
        );
        assert_eq!(
            assistant.turns()[0].answer,
            "The peak is 500 nanometers.\n[PDF p. 1]"
        );
    }
}

#[test]
fn native_http_streams_require_the_providers_terminal_event() {
    for (provider, model, completion) in [
        (Provider::OpenAi, OPENAI_MODEL, "response.completed"),
        (Provider::Anthropic, ANTHROPIC_MODEL, "message_stop"),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let path = stream_profile(profile.path(), provider, model);
        let (initial, terminal) = reply_events(provider, 1);
        let event = format!("event: {completion}");
        let (answer, _) = terminal.split_once(&event).unwrap();
        let visible = initial + answer;
        let (release, response) = held_stream(visible, ": end of stream\r\n\r\n".to_owned());
        let (endpoint, _requests) = http_fixture(vec![response]);
        let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));
        submit_paper_question(&mut assistant);

        assert!(await_partial(&mut assistant).contains("The peak is 500"));
        assert!(assistant.turns().is_empty());

        release.send(()).unwrap();
        wait_for(
            &mut assistant,
            |assistant| !assistant.is_pending(),
            "stream EOF",
        );
        assert!(matches!(
            assistant.notice(),
            Some(super::Notice::Failed(AssistantError::InvalidReply))
        ));
        assert!(assistant.turns().is_empty());
        assert!(assistant.pending_answer().is_none());
        assert_eq!(
            assistant.conversation().unwrap().draft,
            "What peak did they measure?"
        );
    }
}

#[test]
fn a_native_http_error_clears_partial_text_and_preserves_the_question() {
    let openai = json!({
        "type": "response.incomplete",
        "response": {"status": "incomplete", "incomplete_details": {"reason": "max_output_tokens"}},
    });
    let anthropic = json!({
        "type": "error",
        "error": {"type": "overloaded_error", "message": "private fixture diagnostic"},
    });

    for (provider, model, event, expected) in [
        (
            Provider::Gemini,
            GEMINI_MODEL,
            json!({"candidates": [{"finishReason": "MAX_TOKENS"}]}),
            AssistantError::InvalidReply,
        ),
        (
            Provider::Gemini,
            GEMINI_MODEL,
            json!({"error": {"status": "RESOURCE_EXHAUSTED"}}),
            AssistantError::ProviderQuota,
        ),
        (
            Provider::OpenAi,
            OPENAI_MODEL,
            openai,
            AssistantError::InvalidReply,
        ),
        (
            Provider::Anthropic,
            ANTHROPIC_MODEL,
            anthropic,
            AssistantError::ProviderQuota,
        ),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let path = stream_profile(profile.path(), provider, model);
        let (initial, _) = reply_events(provider, 1);
        let (release, response) = held_stream(initial, sse(vec![event]));
        let (endpoint, _requests) = http_fixture(vec![response]);
        let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));
        submit_paper_question(&mut assistant);
        assert_eq!(await_partial(&mut assistant), "The peak is 500");

        release.send(()).unwrap();
        wait_for(
            &mut assistant,
            |assistant| !assistant.is_pending(),
            "native stream error",
        );
        assert!(
            matches!(assistant.notice(), Some(super::Notice::Failed(error)) if error == expected)
        );
        assert!(assistant.turns().is_empty());
        assert!(assistant.pending_answer().is_none());
        assert_eq!(
            assistant.conversation().unwrap().draft,
            "What peak did they measure?"
        );
    }
}

#[test]
fn a_late_http_completion_cannot_finalize_a_cancelled_request() {
    check_cancelled_stream(Provider::OpenAi, OPENAI_MODEL);
    check_cancelled_stream(Provider::Gemini, GEMINI_MODEL);
}

fn check_cancelled_stream(provider: Provider, model: &str) {
    let profile = tempfile::tempdir().unwrap();
    let path = stream_profile(profile.path(), provider, model);
    let (initial, terminal) = reply_events(provider, 99);
    let (release, response) = held_stream(initial, terminal);
    let (endpoint, _requests) = http_fixture(vec![response, reply(provider)]);
    let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));
    submit_paper_question(&mut assistant);
    assert_eq!(await_partial(&mut assistant), "The peak is 500");

    let id = PaperId::new("2611.01234", 2.try_into().unwrap());
    let pages = vec!["The measured spectrum peaks at 500 nanometers.".into()];
    let paper = PaperEvidence {
        id: &id,
        title: "Fixture spectrum",
        current_page: 1,
        pages: &pages,
    };
    press(&mut assistant, KeyCode::Esc, Some(paper));
    let mut updates = Vec::new();
    assistant.poll_with_reply_updates(|update| updates.push(update));
    assert_eq!(
        updates,
        [ReplyUpdate::Cancelled {
            paper_id: id.clone()
        }]
    );
    assert!(assistant.pending_answer().is_none());

    release.send(()).unwrap();
    assert!(assistant.usage.tokens.is_none());
    press(&mut assistant, KeyCode::Enter, Some(paper));
    wait_for(
        &mut assistant,
        |assistant| !assistant.is_pending(),
        "completed retry",
    );
    assert_eq!(assistant.turns().len(), 1);
    assert_eq!(assistant.turns()[0].cited_pages, [1]);
}

fn stream_profile(
    directory: &std::path::Path,
    provider: Provider,
    model: &str,
) -> std::path::PathBuf {
    let path = directory.join("provider.json");
    let mut preferences = Profile::new(provider, model);
    preferences.key_source = KeySource::Environment;
    preferences.stage(&path).unwrap().persist(&path).unwrap();

    path
}

fn held_stream(initial: String, terminal: String) -> (mpsc::Sender<()>, FixtureResponse) {
    let (release, hold) = mpsc::channel();
    let mut response = sse_response(initial, terminal);
    response.hold = Some(hold);

    (release, response)
}

fn await_partial(assistant: &mut Assistant) -> String {
    let started = Instant::now();

    loop {
        let mut partial = None;
        assistant.poll_with_reply_updates(|update| {
            if let ReplyUpdate::Partial { markdown, .. } = update {
                partial = Some(markdown);
            }
        });
        if let Some(partial) = partial {
            return partial;
        }

        assert!(
            started.elapsed() < DEADLINE,
            "No partial answer from provider"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn reply_events(provider: Provider, page: usize) -> (String, String) {
    response_events(provider, page, true)
}

fn response_events(provider: Provider, page: usize, include_usage: bool) -> (String, String) {
    let prefix = r#"{"passages":[{"text":"The peak is 500"#;
    let suffix = format!(r#" nanometers.","pages":[{page}]}}],"evidence_limit":""}}"#);
    if provider == Provider::Gemini {
        let initial = json!({"candidates": [{
            "content": {"parts": [{"thought": true, "text": "hidden"}, {"text": prefix}]}
        }]});
        let mut terminal = json!({
            "candidates": [{
                "content": {"parts": [{"text": suffix}]},
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "totalTokenCount": 12400,
                "thoughtsTokenCount": 300,
                "cachedContentTokenCount": 1000
            }
        });

        if !include_usage {
            terminal.as_object_mut().unwrap().remove("usageMetadata");
        }

        return (sse(vec![initial]), sse(vec![terminal]));
    }

    let (mut initial, mut terminal) = if provider == Provider::OpenAi {
        let text = format!("{prefix}{suffix}");
        let initial = vec![
            json!({"type": "response.created"}),
            json!({"type": "response.output_text.delta", "delta": prefix}),
        ];
        let terminal = vec![
            json!({"type": "response.output_text.delta", "delta": suffix}),
            json!({
                "type": "response.completed",
                "response": {
                    "status": "completed",
                    "usage": {
                        "total_tokens": 12400,
                        "input_tokens_details": {"cached_tokens": 1000},
                        "output_tokens_details": {"reasoning_tokens": 300}
                    },
                    "output": [{"type": "message", "content": [{"type": "output_text", "text": text}]}]
                },
            }),
        ];
        (initial, terminal)
    } else {
        let initial = vec![
            json!({
                "type": "message_start",
                "message": {"usage": {
                    "input_tokens": 10000,
                    "cache_read_input_tokens": 1000,
                    "cache_creation_input_tokens": 400,
                    "output_tokens": 1
                }}
            }),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": prefix}}),
        ];
        let terminal = vec![
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": suffix}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "usage": {"output_tokens": 200}}),
            json!({
                "type": "message_delta",
                "delta": {"stop_reason": "end_turn"},
                "usage": {"output_tokens": 1000}
            }),
            json!({"type": "message_stop"}),
        ];
        (initial, terminal)
    };

    if !include_usage {
        for event in initial.iter_mut().chain(&mut terminal) {
            for field in ["message", "response"] {
                if let Some(object) = event[field].as_object_mut() {
                    object.remove("usage");
                }
            }
            event.as_object_mut().unwrap().remove("usage");
        }
    }

    (sse(initial), sse(terminal))
}

fn sse(events: Vec<Value>) -> String {
    events
        .into_iter()
        .map(|event| {
            let data = format!("data: {event}\r\n\r\n");
            match event["type"].as_str() {
                Some(name) => format!("event: {name}\r\n{data}"),
                None => data,
            }
        })
        .collect()
}

fn reply(provider: Provider) -> FixtureResponse {
    let (initial, terminal) = reply_events(provider, 1);

    sse_response(initial, terminal)
}

fn sse_response(initial: String, terminal: String) -> FixtureResponse {
    FixtureResponse {
        status: 200,
        content_type: "text/event-stream",
        initial,
        terminal,
        hold: None,
    }
}

struct LockedStore;

impl SecretStore for LockedStore {
    fn get(&self, _: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        Err(AssistantError::CredentialStore)
    }

    fn set(&self, _: Provider, _: &[u8]) -> Result<(), AssistantError> {
        panic!("A locked store must not be overwritten");
    }

    fn delete(&self, _: Provider) -> Result<(), AssistantError> {
        panic!("A locked store must not be cleared");
    }
}

#[derive(Default)]
struct MemoryStore(Mutex<Vec<(Provider, SecretSlice<u8>)>>);

impl SecretStore for MemoryStore {
    fn get(&self, provider: Provider) -> Result<Option<SecretSlice<u8>>, AssistantError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .find(|(owner, _)| *owner == provider)
            .map(|(_, key)| key.clone()))
    }

    fn set(&self, provider: Provider, key: &[u8]) -> Result<(), AssistantError> {
        let mut keys = self.0.lock().unwrap();
        keys.retain(|(owner, _)| *owner != provider);
        keys.push((provider, key.to_vec().into()));

        Ok(())
    }

    fn delete(&self, provider: Provider) -> Result<(), AssistantError> {
        self.0
            .lock()
            .unwrap()
            .retain(|(owner, _)| *owner != provider);
        Ok(())
    }
}

struct Request {
    headers: String,
    body: Value,
}

struct FixtureResponse {
    status: u16,
    content_type: &'static str,
    initial: String,
    terminal: String,
    hold: Option<mpsc::Receiver<()>>,
}

fn json_response(status: u16, response: Value) -> FixtureResponse {
    FixtureResponse {
        status,
        content_type: "application/json",
        initial: response.to_string(),
        terminal: String::new(),
        hold: None,
    }
}

fn http_fixture(responses: Vec<FixtureResponse>) -> (String, mpsc::Receiver<Request>) {
    let (endpoint, requests, _) = observed_http_fixture(responses);
    (endpoint, requests)
}

fn observed_http_fixture(
    responses: Vec<FixtureResponse>,
) -> (String, mpsc::Receiver<Request>, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let remaining = listener.try_clone().unwrap();
    // On Windows the cloned listener may otherwise block when checking for extra requests.
    listener.set_nonblocking(true).unwrap();
    remaining.set_nonblocking(true).unwrap();

    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || {
        for response in responses {
            let mut stream = accept(&listener);
            let request = read_request(&mut stream);
            let length = response.initial.len() + response.terminal.len();

            write!(
                stream,
                "HTTP/1.1 {} Fixture\r\n\
                Content-Type: {}\r\n\
                Content-Length: {length}\r\n\
                Connection: close\r\n\r\n{}",
                response.status, response.content_type, response.initial
            )
            .unwrap();
            let _ = sender.send(request);

            if let Some(hold) = response.hold
                && hold.recv_timeout(DEADLINE).is_err()
            {
                continue;
            }

            let _ = stream.write_all(response.terminal.as_bytes());
        }
    });

    (endpoint, receiver, remaining)
}

// All expected responses have completed. A stale client must not even connect.
fn assert_no_extra_connection(listener: &TcpListener) {
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

fn accept(listener: &TcpListener) -> TcpStream {
    let started = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(DEADLINE)).unwrap();
                return stream;
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    && started.elapsed() < DEADLINE =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("Mock provider did not receive a request: {error}"),
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Request {
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        headers.push_str(&line.to_ascii_lowercase());
    }
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |value| value.parse().unwrap());
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };

    Request { headers, body }
}

fn model_row(assistant: &Assistant) -> String {
    use ratatui::style::Color;

    let mut terminal = Terminal::new(TestBackend::new(SCREEN.width, SCREEN.height)).unwrap();
    terminal
        .draw(|frame| {
            assistant.draw(frame, SCREEN, Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let screen = terminal.backend().to_string();
    screen
        .lines()
        .find(|row| row.contains(assistant.model_label()))
        .unwrap()
        .to_owned()
}

#[test]
fn api_usage_counts_each_token_once_for_saved_and_environment_keys() {
    for (provider, model, key) in [
        (Provider::OpenAi, OPENAI_MODEL, OPENAI_KEY),
        (Provider::Anthropic, ANTHROPIC_MODEL, ANTHROPIC_KEY),
        (Provider::Gemini, GEMINI_MODEL, GEMINI_KEY),
    ] {
        for source in [KeySource::Saved, KeySource::Environment] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("provider.json");
            let mut profile = Profile::new(provider, model);
            profile.key_source = source.clone();
            profile.stage(&path).unwrap().persist(&path).unwrap();

            let store = Arc::new(MemoryStore::default());
            if source == KeySource::Saved {
                store.set(provider, key.as_bytes()).unwrap();
            }

            let (initial, terminal) = response_events(provider, 1, false);
            let missing = sse_response(initial, terminal);
            let (endpoint, _requests) = http_fixture(vec![reply(provider), missing]);
            let mut assistant = local(&path, &endpoint, &store);
            ask_about_paper(&mut assistant);

            let row = model_row(&assistant);
            assert!(row.contains("12.4K"), "{provider:?} {source:?} {row}");

            ask_about_paper(&mut assistant);
            assert_eq!(assistant.usage.tokens, None);
            assert!(!model_row(&assistant).contains("12.4K"));
        }
    }
}

#[cfg(unix)]
fn login_paper(id: &PaperId) -> PaperEvidence<'_> {
    PaperEvidence {
        id,
        title: "Fixture spectrum",
        current_page: 1,
        pages: &[],
    }
}

#[cfg(unix)]
fn fixture_codex(root: &std::path::Path) -> crate::assistant::Codex {
    let script = root.join("codex.sh");
    std::fs::write(
        &script,
        r#"
        if [ "$1" = login ]; then
            echo "Logged in using ChatGPT" >&2
            exit 0
        fi
        exec python3 "$(/usr/bin/dirname "$0")/codex_app_server.py"
    "#,
    )
    .unwrap();
    std::fs::write(
        root.join("codex_app_server.py"),
        include_str!("../../tests/fixtures/assistant/codex_app_server.py"),
    )
    .unwrap();

    crate::assistant::Codex::for_test_script(script, DEADLINE)
}

#[cfg(unix)]
#[test]
fn failed_chatgpt_login_returns_to_method_selection_without_switching_to_a_key() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("provider.json");
    let script = directory.path().join("failed-login.sh");
    std::fs::write(&script, "exit 1\n").unwrap();

    let mut assistant = Assistant::with_profile(profile.clone());
    assistant.providers.backends.codex = crate::assistant::Codex::for_test_script(script, DEADLINE);

    submit(&mut assistant, "/login", None);
    press(&mut assistant, KeyCode::Enter, None);
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "Sign in with ChatGPT using codex login");

    let dialog = render_dialog(&assistant);
    assert!(dialog.contains("› Sign in with ChatGPT"));
    assert!(!profile.exists());

    press(&mut assistant, KeyCode::Down, None);
    press(&mut assistant, KeyCode::Enter, None);
    assert!(render_dialog(&assistant).contains("Enter an API key"));
}

#[cfg(unix)]
#[test]
fn chatgpt_login_reads_limits_once_before_any_prompt() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut assistant = Assistant::with_profile(root.join("provider.json"));
    assistant.providers.backends.codex = fixture_codex(root);
    let id = PaperId::new("2611.01234", 2.try_into().unwrap());
    let paper = login_paper(&id);
    assistant.select_paper(Some(&id));

    let blank = model_row(&assistant);

    let limits = root.join("login-limits");
    let reads = root.join("limit-reads");
    let five_hour = json!({"windowDurationMins": 300, "usedPercent": 45});
    let weekly = json!({"windowDurationMins": 10080, "usedPercent": 100});
    let response = json!({
        "rateLimitsByLimitId": {
            "codex": {"primary": weekly, "secondary": five_hour}
        }
    });
    std::fs::write(&limits, response.to_string()).unwrap();

    connect_codex_in_browser(&mut assistant, Some(paper));
    press(&mut assistant, KeyCode::Enter, None);
    wait_for(
        &mut assistant,
        |chat| chat.login_usage.is_empty(),
        "weekly quota",
    );
    assert!(model_row(&assistant).contains("weekly 0% left"));
    assert_eq!(std::fs::read_to_string(&reads).unwrap().lines().count(), 1);

    let response = json!({"rateLimits": {"limitId": "codex", "secondary": five_hour}});
    std::fs::write(&limits, response.to_string()).unwrap();

    connect_codex_in_browser(&mut assistant, Some(paper));
    press(&mut assistant, KeyCode::Enter, None);
    wait_for(
        &mut assistant,
        |chat| chat.login_usage.is_empty(),
        "five-hour quota",
    );
    assert!(model_row(&assistant).contains("5h 55% left"));

    std::fs::remove_file(limits).unwrap();
    connect_codex_in_browser(&mut assistant, Some(paper));
    wait_for(
        &mut assistant,
        |chat| chat.login_usage.is_empty(),
        "failed quota read",
    );
    assert!(render_dialog(&assistant).contains("Connected to ChatGPT / Codex"));
    press(&mut assistant, KeyCode::Enter, None);
    assert_eq!(model_row(&assistant), blank);
    assert!(assistant.notice().is_none());
    assert_eq!(std::fs::read_to_string(reads).unwrap().lines().count(), 3);
    assert!(!root.join("thread").exists());
    assert!(!root.join("prompt").exists());
}

#[cfg(unix)]
#[test]
fn a_slow_login_read_cannot_replace_the_first_reply() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut assistant = Assistant::with_profile(root.join("provider.json"));
    assistant.providers.backends.codex = fixture_codex(root);
    let id = PaperId::new("2611.01234", 2.try_into().unwrap());
    let paper = login_paper(&id);
    assistant.select_paper(Some(&id));

    let response = json!({
        "rateLimits": {
            "limitId": "codex",
            "primary": {"windowDurationMins": 300, "usedPercent": 45}
        }
    });
    std::fs::write(root.join("login-limits"), response.to_string()).unwrap();
    std::fs::write(root.join("pause-limits"), "").unwrap();

    connect_codex_in_browser(&mut assistant, Some(paper));
    press(&mut assistant, KeyCode::Enter, None);
    wait_for(
        &mut assistant,
        |_| root.join("limit-reads").exists(),
        "quota request",
    );
    assert!(!assistant.is_pending());

    submit_paper_question(&mut assistant);
    assert!(assistant.login_usage.is_empty());
    std::fs::write(root.join("release-limits"), "").unwrap();
    wait_for(&mut assistant, |chat| !chat.is_pending(), "first answer");
    assert_eq!(assistant.turns().len(), 1);
    assert!(!model_row(&assistant).contains("% left"));
}

#[cfg(unix)]
fn codex_row(before: Value, after: Value) -> String {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(root.join("before-ack"), before.to_string()).unwrap();
    std::fs::write(root.join("after-ack"), after.to_string()).unwrap();

    let mut assistant = Assistant::new(fixture_codex(root));
    ask_about_paper(&mut assistant);
    model_row(&assistant)
}

#[cfg(unix)]
#[test]
fn codex_row_prefers_identified_windows_over_the_last_response() {
    let tokens = json!({
        "method": "thread/tokenUsage/updated",
        "params": {
            "threadId": "fixture-thread",
            "turnId": "fixture-turn",
            "tokenUsage": {
                "total": {"totalTokens": 45000},
                "last": {"totalTokens": 12400, "cachedInputTokens": 300}
            }
        }
    });
    let limits = |primary: Value, secondary: Value| {
        json!({
            "method": "account/rateLimits/updated",
            "params": {"rateLimits": {
                "limitId": "codex",
                "primary": primary,
                "secondary": secondary
            }}
        })
    };
    let weekly = json!({"windowDurationMins": 10080, "usedPercent": 30});
    let short = json!({"windowDurationMins": 300, "usedPercent": 45});
    let mut unrelated = limits(weekly.clone(), short.clone());
    unrelated["params"]["rateLimits"]["limitId"] = json!("other");
    let mut exhausted = weekly.clone();
    exhausted["usedPercent"] = json!(100);

    let early = limits(weekly.clone(), short.clone());
    let sparse = limits(short.clone(), Value::Null);
    let row = codex_row(json!([early]), json!([tokens, sparse]));
    assert!(row.contains("weekly 70% left"), "{row}");
    assert!(!row.contains("5h") && !row.contains("12.4K"));

    let both = limits(short.clone(), exhausted);
    assert!(codex_row(json!([tokens]), json!([both])).contains("weekly 0% left"));
    assert!(codex_row(json!([sparse]), json!([tokens, unrelated])).contains("5h 55% left"));

    let compacted = json!({
        "method": "thread/compacted",
        "params": {"threadId": "fixture-thread", "turnId": "fixture-turn"}
    });
    let mut late = tokens.clone();
    late["params"]["turnId"] = json!("old");
    let row = codex_row(json!([tokens]), json!([compacted, late]));
    assert_eq!(row, codex_row(json!([]), json!([])));
    assert!(codex_row(json!([compacted]), json!([tokens])).contains("12.4K"));
}

#[test]
fn changed_login_during_generation_suppresses_the_old_count() {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::OpenAi, OPENAI_MODEL);
    let (initial, terminal) = reply_events(Provider::OpenAi, 1);
    let (release, response) = held_stream(initial, terminal);
    let (endpoint, _requests) = http_fixture(vec![response]);
    let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));
    submit_paper_question(&mut assistant);
    assert_eq!(await_partial(&mut assistant), "The peak is 500");

    let mut changed = Profile::load(&path).unwrap();
    changed.credential_revision = Some(uuid::Uuid::new_v4());
    changed.stage(&path).unwrap().persist(&path).unwrap();

    release.send(()).unwrap();
    wait_for(
        &mut assistant,
        |chat| !chat.is_pending(),
        "reply after login change",
    );
    assert_eq!(assistant.usage.tokens, None);
}

const COPILOT_INDEX: usize = 5;

#[test]
fn copilot_discloses_paper_access_before_github_sign_in() {
    let directory = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::with_profile(directory.path().join("provider.json"));
    submit(&mut assistant, "/login", None);

    for _ in 0..COPILOT_INDEX {
        press(&mut assistant, KeyCode::Down, None);
    }
    assert!(render_dialog(&assistant).contains("› GitHub Copilot"));

    press(&mut assistant, KeyCode::Enter, None);
    let dialog = render_dialog(&assistant);
    assert!(dialog.contains("GitHub Copilot receives paper excerpts and chat"));
    assert!(dialog.contains("Sign in with your browser"));
    assert!(dialog.contains("Sign in with a device code"));
    assert!(!dialog.contains("API key"));
    assert!(!dialog.contains("environment"));

    let mut narrow = Terminal::new(TestBackend::new(40, 17)).unwrap();
    narrow
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    assert!(
        narrow
            .backend()
            .to_string()
            .contains("Copilot gets excerpts and chat")
    );
}

#[test]
fn copilot_requires_a_verified_account_and_explicit_model_across_restarts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let mut profile = Profile::new(Provider::Copilot, "fixture-model");
    profile.key_source = KeySource::Copilot("test-reader".into());
    assert!(profile.stage(&path).is_err());

    profile.credential_revision = Some(uuid::Uuid::new_v4());
    profile.stage(&path).unwrap().persist(&path).unwrap();
    let saved = Profile::load(&path).unwrap();
    assert_eq!(saved.copilot_account().unwrap(), "test-reader");

    profile.key_source = KeySource::Copilot("another-reader".into());
    assert_eq!(
        crate::assistant::provider_settings::check_profile(Some(&path), &profile),
        Err(AssistantError::ProviderPreferencesChanged)
    );

    for source in [
        KeySource::Saved,
        KeySource::Environment,
        KeySource::Copilot("reader@host".into()),
    ] {
        profile.key_source = source;
        assert!(profile.stage(&path).is_err());
    }

    let mut automatic = saved.clone();
    automatic.model = "Auto".into();
    assert!(automatic.stage(&path).is_err());

    let mut other_provider = saved;
    other_provider.provider = Provider::OpenAi;
    assert!(other_provider.stage(&path).is_err());
}

#[cfg(unix)]
#[test]
fn copilot_device_login_retries_an_empty_catalog_and_routes_auto_after_restart() {
    use std::env;
    use std::path::Path;

    const PEER: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/app/tests/fixtures/assistant/copilot.py"
    );
    const CHILD: &str = "DIDAKT_COPILOT_TEST_HOME";

    // Keep the runtime override and synthetic home out of parallel provider tests.
    let Some(home) = env::var_os(CHILD) else {
        let directory = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(env::current_exe().unwrap());
        child
            .args(["--exact", thread::current().name().unwrap(), "--nocapture"])
            .env_clear()
            .env(CHILD, directory.path())
            .env("HOME", directory.path())
            .env(
                "PATH",
                env::var_os("PATH").expect("Python 3 must be on PATH"),
            )
            .env("COPILOT_CLI_PATH", PEER)
            .env("GH_TOKEN", "must-not-reach-runtime");

        if let Some(profile) = env::var_os("LLVM_PROFILE_FILE") {
            child.env("LLVM_PROFILE_FILE", profile);
        }

        assert!(child.status().unwrap().success());
        assert!(directory.path().join("provider.json").is_file());
        return;
    };

    assert_eq!(env::var_os("HOME").unwrap(), home);
    assert_eq!(env::var_os("COPILOT_CLI_PATH").unwrap(), PEER);
    let path = Path::new(&home).join("provider.json");
    let mut assistant = Assistant::with_profile(path.clone());
    submit(&mut assistant, "/login", None);
    for _ in 0..COPILOT_INDEX {
        press(&mut assistant, KeyCode::Down, None);
    }
    assert!(render_dialog(&assistant).contains("› GitHub Copilot"));
    press(&mut assistant, KeyCode::Enter, None);
    press(&mut assistant, KeyCode::Down, None);
    assert!(render_dialog(&assistant).contains("› Sign in with a device code"));
    press(&mut assistant, KeyCode::Enter, None);

    wait_screen(&mut assistant, "No models available yet");
    assert!(!path.exists());
    std::fs::write(Path::new(&home).join("offer-auto"), "").unwrap();
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "› Auto");
    assert!(!path.exists());
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "Connected to GitHub Copilot");
    drop(assistant);

    let profile = Profile::load(&path).unwrap();
    assert_eq!(profile.copilot_account().unwrap(), "test-reader");
    assert_eq!(profile.model, "auto");

    let mut reopened = Assistant::with_profile(path);
    submit(&mut reopened, "/model", None);
    wait_screen(&mut reopened, "› Auto");
    press(&mut reopened, KeyCode::Esc, None);
    ask_about_paper(&mut reopened);
}

#[test]
fn dialog_provider_requires_a_visible_label_for_click_and_enter() {
    let profile = tempfile::tempdir().unwrap();
    let mut assistant = Assistant::with_profile(profile.path().join("provider.json"));
    submit(&mut assistant, "/login", None);
    let mut terminal = Terminal::new(TestBackend::new(5, 16)).unwrap();
    terminal
        .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
        .unwrap();
    let marker = scrollbar_point(&terminal, "›");
    let click = mouse_at(marker, MouseEventKind::Down(MouseButton::Left));

    assistant.handle_provider_dialog(Event::Mouse(click));
    assistant.handle_provider_dialog(Event::Key(KeyCode::Enter.into()));
    assert!(render_dialog(&assistant).contains("Choose a provider"));

    press(&mut assistant, KeyCode::Enter, None);
    assert!(render_dialog(&assistant).contains("Choose a sign-in method"));
}
