use super::*;

const OPENCODE_INDEX: usize = 6;
const MODELS: &[&str] = &["coast-mini", "ridge-large", "ridge-mini", "team/Basin:free"];
// "opencode:opencode-fixture-password" in the lowercase form kept by the HTTP fixture.
const CREDENTIALS: &str =
    "authorization: basic b3blbmnvzgu6b3blbmnvzgutzml4dhvyzs1wyxnzd29yza==\r\n";

fn catalog(ids: &[&str]) -> FixtureResponse {
    let models: Vec<_> = ids
        .iter()
        .map(|id| json!({"providerID": "lab", "id": id, "enabled": true, "status": "active"}))
        .collect();

    json_response(200, json!({"data": models}))
}

fn answer() -> FixtureResponse {
    let text = json!({
        "passages": [{"text": "The peak is 500 nanometers.", "pages": [1]}],
        "evidence_limit": ""
    });

    json_response(
        200,
        json!({"data": {"text": format!("```json\n{text}\n```")}}),
    )
}

// Route OpenCode to a fixture. The real registration file must stay out of tests.
fn connect(directory: &std::path::Path, endpoint: &str) -> Assistant {
    let registration = directory.join("service.json");
    let service = json!({"url": endpoint, "password": "opencode-fixture-password"});
    std::fs::write(&registration, service.to_string()).unwrap();

    let path = directory.join("provider.json");
    let mut assistant = local(&path, endpoint, &Arc::new(MemoryStore::default()));
    assistant.providers.backends.opencode = Some(registration);

    assistant
}

fn open_picker(directory: &std::path::Path, ids: &[&str], current: &str) -> Assistant {
    let path = directory.join("provider.json");
    Profile::new(Provider::OpenCode, current)
        .stage(&path)
        .unwrap()
        .persist(&path)
        .unwrap();

    let (endpoint, _requests) = http_fixture(vec![catalog(ids)]);
    let mut assistant = connect(directory, &endpoint);
    submit(&mut assistant, "/model", None);
    wait_screen(&mut assistant, &format!("› {current} (current)"));

    assistant
}

fn wait_closed(assistant: &mut Assistant) {
    wait_for(
        assistant,
        |assistant| !assistant.provider_dialog_open(),
        "model picker to close after saving",
    );
}

#[test]
fn opencode_login_filters_models_and_keeps_the_question_after_a_failure() {
    let directory = tempfile::tempdir().unwrap();
    let failure = json!({
        "_tag": "ProviderRequestError",
        "reason": "authentication",
        "message": "private fixture diagnostic"
    });
    let (endpoint, requests) = http_fixture(vec![
        catalog(MODELS),
        json_response(502, failure),
        catalog(MODELS),
        answer(),
    ]);
    let mut assistant = connect(directory.path(), &endpoint);

    submit(&mut assistant, "/login", None);
    for _ in 0..OPENCODE_INDEX {
        press(&mut assistant, KeyCode::Down, None);
    }
    assert!(render_dialog(&assistant).contains("› OpenCode"));

    // Start the service only after the first attempt cannot find it.
    let registration = directory.path().join("service.json");
    let stopped = directory.path().join("stopped.json");
    std::fs::rename(&registration, &stopped).unwrap();
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(
        &mut assistant,
        "Cannot reach OpenCode. Start it with opencode",
    );
    std::fs::rename(&stopped, &registration).unwrap();
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "› lab/coast-mini");
    submit(&mut assistant, "/mini RIDGE", None);
    wait_screen(&mut assistant, "Connected to OpenCode with lab/ridge-mini.");
    press(&mut assistant, KeyCode::Esc, None);

    submit_paper_question(&mut assistant);
    wait_for(
        &mut assistant,
        |assistant| !assistant.is_pending(),
        "OpenCode failure",
    );
    assert!(matches!(
        assistant.notice(),
        Some(super::super::Notice::Failed(AssistantError::OpenCodeSignIn))
    ));
    assert!(assistant.turns().is_empty());
    let conversation = assistant.conversation_mut().unwrap();
    assert_eq!(conversation.draft, "What peak did they measure?");
    conversation.clear_draft();

    submit(&mut assistant, "/model", None);
    wait_screen(&mut assistant, "› lab/ridge-mini (current)");
    submit(&mut assistant, "/basin", None);
    wait_closed(&mut assistant);
    assert_eq!(assistant.model_label(), "lab/team/Basin:free");
    ask_about_paper(&mut assistant);

    let saved = std::fs::read_to_string(directory.path().join("provider.json")).unwrap();
    assert!(saved.contains("lab/team/Basin:free") && !saved.contains("password"));

    let requests: Vec<_> = requests.iter().collect();
    assert_eq!(requests.len(), 4);
    for request in &requests {
        assert!(request.headers.contains(CREDENTIALS), "{}", request.headers);
    }
    assert_eq!(
        requests[1].body["model"],
        json!({"providerID": "lab", "id": "ridge-mini"})
    );
    assert_eq!(
        requests[3].body["model"],
        json!({"providerID": "lab", "id": "team/Basin:free"})
    );

    let prompt = requests[3].body["prompt"].as_str().unwrap();
    let (instructions, input) = prompt.split_once("\n\nJSON input:\n").unwrap();
    assert_chat_instructions(instructions);
    let (input, _) = input.rsplit_once("\n\n").unwrap();
    assert_grounded(input);
}

#[test]
fn a_model_filter_captures_typing_until_escape_restores_the_list() {
    let directory = tempfile::tempdir().unwrap();
    let mut assistant = open_picker(directory.path(), MODELS, "lab/ridge-large");
    let opened = render_dialog(&assistant);

    // Letters navigate only while no filter is being typed.
    press(&mut assistant, KeyCode::Char('k'), None);
    assert!(render_dialog(&assistant).contains("› lab/coast-mini"));
    press(&mut assistant, KeyCode::Char('j'), None);
    press(&mut assistant, KeyCode::Char('/'), None);
    let empty = render_dialog(&assistant);
    assert!(empty.contains("/ Filter models"), "{empty}");
    assert!(empty.contains("› lab/ridge-large (current)"), "{empty}");
    assert!(empty.contains("lab/coast-mini"), "{empty}");

    type_text(&mut assistant, "jk", None);
    let missing = render_dialog(&assistant);
    assert!(missing.contains("/ jk"), "{missing}");
    assert!(missing.contains("No matching models"), "{missing}");
    assert!(!missing.contains("lab/coast-mini"), "{missing}");
    assert!(!missing.contains("Select"), "{missing}");
    press(&mut assistant, KeyCode::Enter, None);
    assert_eq!(render_dialog(&assistant), missing);

    press(&mut assistant, KeyCode::Backspace, None);
    press(&mut assistant, KeyCode::Backspace, None);
    assert_eq!(render_dialog(&assistant), empty);

    type_text(&mut assistant, "lab/ mini", None);
    let filtered = render_dialog(&assistant);
    assert!(filtered.contains("/ lab/ mini"), "{filtered}");
    assert!(filtered.contains("› lab/coast-mini"), "{filtered}");
    assert!(!filtered.contains("Basin"), "{filtered}");
    press(&mut assistant, KeyCode::Down, None);
    press(&mut assistant, KeyCode::Down, None);
    assert!(render_dialog(&assistant).contains("› lab/ridge-mini"));
    press(&mut assistant, KeyCode::Up, None);
    assert!(render_dialog(&assistant).contains("› lab/coast-mini"));

    press(&mut assistant, KeyCode::Esc, None);
    assert_eq!(render_dialog(&assistant), opened);
    press(&mut assistant, KeyCode::Esc, None);
    assert!(!assistant.provider_dialog_open());
}

#[test]
fn clicks_and_the_wheel_follow_the_filtered_rows() {
    for (width, height) in [(100, 20), (44, 9), (40, 7), (24, 4), (24, 1)] {
        let directory = tempfile::tempdir().unwrap();
        let mut assistant = open_picker(directory.path(), MODELS, "lab/ridge-large");
        type_text(&mut assistant, "/ridge", None);

        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut draw = |assistant: &Assistant| {
            terminal
                .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
                .unwrap();
            scrollbar_point(&terminal, "›")
        };

        // Scroll when both matches do not fit. Otherwise the second one is on the next row.
        let first = draw(&assistant);
        let wheel = mouse_at(first, MouseEventKind::ScrollDown);
        assert!(assistant.handle_provider_dialog(Event::Mouse(wheel)));
        let selected = draw(&assistant);
        let next_row = u16::from(height > 7);
        let target = Position::new(selected.x + 4, selected.y + next_row);
        let click = mouse_at(target, MouseEventKind::Down(MouseButton::Left));
        assert!(assistant.handle_provider_dialog(Event::Mouse(click)));

        wait_closed(&mut assistant);
        assert_eq!(
            assistant.model_label(),
            "lab/ridge-mini",
            "{width}x{height}"
        );
    }
}

#[test]
fn an_overflowing_picker_offers_the_filter_and_keeps_the_end_of_long_names() {
    let ids: Vec<_> = (10..40)
        .map(|version| format!("reader-with-a-long-name-v{version}"))
        .collect();
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    let directory = tempfile::tempdir().unwrap();
    let current = "lab/reader-with-a-long-name-v10";
    let mut assistant = open_picker(directory.path(), &ids, current);

    let mut terminal = Terminal::new(TestBackend::new(34, 14)).unwrap();
    let mut draw = |assistant: &Assistant| {
        terminal
            .draw(|frame| assistant.draw_provider_dialog(frame, frame.area()))
            .unwrap();
        terminal.backend().to_string()
    };

    let picker = draw(&assistant);
    assert!(picker.contains("/ Filter models"), "{picker}");
    assert!(
        picker.contains("› …reader-with-a-long-name-v10"),
        "{picker}"
    );
    assert!(
        picker.contains("  …reader-with-a-long-name-v11"),
        "{picker}"
    );
    assert!(picker.contains("Enter  Select"), "{picker}");

    type_text(&mut assistant, "/v39", None);
    let filtered = draw(&assistant);
    assert!(filtered.contains("/ v39"), "{filtered}");
    assert!(filtered.contains("-with-a-long-name-v39"), "{filtered}");
    assert!(!filtered.contains("name-v11"), "{filtered}");
}

#[test]
fn the_filter_searches_display_names_for_every_provider() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let mut assistant = Assistant::with_profile(path.clone());

    submit(&mut assistant, "/model", None);
    type_text(&mut assistant, "/LUNA gpt-6", None);
    let screen = render_dialog(&assistant);
    assert!(screen.contains("› GPT-6 Luna"), "{screen}");
    assert!(!screen.contains("GPT-5.6"), "{screen}");

    press(&mut assistant, KeyCode::Enter, None);
    wait_closed(&mut assistant);
    assert_eq!(Profile::load(&path).unwrap().model, "gpt-6-luna");
}
