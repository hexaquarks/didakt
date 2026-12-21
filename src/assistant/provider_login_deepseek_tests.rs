use super::*;

pub(super) const KEY: &str = "deepseek-fixture-key";
const MODEL: &str = "deepseek-v4-pro";
const DONE: &str = "data: [DONE]\r\n\r\n";

fn catalog() -> FixtureResponse {
    let models = json!({
        "data": [
            {"id": "unlisted"},
            {"id": "deepseek-v4-flash"},
            {"id": MODEL},
            {"id": "deepseek-flash"}
        ]
    });

    json_response(200, models)
}

fn chunk(content: &str, finish: Option<&str>) -> Value {
    let choice = json!({
        "index": 0,
        "delta": {"content": content, "reasoning_content": "hidden"},
        "finish_reason": finish
    });

    json!({"model": MODEL, "choices": [choice]})
}

fn answer() -> FixtureResponse {
    let first = r#"{"passages":[{"text":"The peak is 500"#;
    let last = r#" nanometers.","pages":[1]}],"evidence_limit":""}"#;
    let initial = sse(vec![chunk(first, None)]);
    let terminal = sse(vec![chunk(last, None), chunk("", Some("stop"))]);

    sse_response(initial, terminal + DONE)
}

#[test]
fn saved_key_login_and_follow_up_use_only_the_selected_deepseek_model() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let store = Arc::new(MemoryStore::default());
    let (endpoint, requests) =
        http_fixture(vec![catalog(), catalog(), answer(), catalog(), answer()]);
    let mut assistant = local(&path, &endpoint, &store);

    submit(&mut assistant, "/login", None);
    for _ in 0..4 {
        press(&mut assistant, KeyCode::Down, None);
    }
    assert!(render_dialog(&assistant).contains("› DeepSeek API"));
    press(&mut assistant, KeyCode::Enter, None);
    assert!(render_dialog(&assistant).contains("DeepSeek receives paper excerpts and chat"));
    assert!(render_dialog(&assistant).contains("Enter an API key"));
    assert!(assistant.handle_provider_dialog(Event::Paste(KEY.into())));
    assert!(!render_dialog(&assistant).contains(KEY));
    press(&mut assistant, KeyCode::Enter, None);

    wait_screen(&mut assistant, "› DeepSeek Flash");
    let picker = render_dialog(&assistant);
    assert!(!picker.contains("unlisted"));
    assert!(!picker.contains("deepseek-v4-flash"));
    press(&mut assistant, KeyCode::Down, None);
    press(&mut assistant, KeyCode::Enter, None);
    wait_screen(&mut assistant, "Connected to DeepSeek API");
    assert!(!std::fs::read_to_string(&path).unwrap().contains(KEY));
    assert_eq!(Profile::load(&path).unwrap().key_source, KeySource::Saved);
    assert_eq!(
        store
            .get(Provider::DeepSeek)
            .unwrap()
            .unwrap()
            .expose_secret(),
        KEY
    );

    let login = requests.recv_timeout(DEADLINE).unwrap();
    assert!(login.headers.starts_with("get /models "));
    let mut reopened = local(&path, &endpoint, &store);
    assert_eq!(reopened.model_label(), "DeepSeek V4 Pro");

    for history in 0..=1 {
        ask_about_paper(&mut reopened);
        let check = requests.recv_timeout(DEADLINE).unwrap();
        assert!(check.headers.starts_with("get /models "));
        assert!(check.body.is_null());

        let question = requests.recv_timeout(DEADLINE).unwrap();
        assert!(question.headers.starts_with("post /chat/completions "));
        assert_prompt(&question.body, history);

        for request in [check, question] {
            assert!(
                request
                    .headers
                    .contains(&format!("authorization: bearer {KEY}\r\n"))
            );
            assert!(!request.body.to_string().contains(KEY));
        }
    }
}

fn assert_prompt(body: &Value, history: usize) {
    assert_eq!(body["model"], MODEL);
    assert_eq!(body["stream"], true);
    assert_eq!(body["thinking"]["type"], "disabled");
    assert_eq!(body["response_format"]["type"], "json_object");

    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "system");
    let instructions = messages[0]["content"].as_str().unwrap();
    assert_chat_instructions(instructions);
    assert!(instructions.contains(&answer_schema().to_string()));

    assert_eq!(messages[1]["role"], "user");
    let input = messages[1]["content"].as_str().unwrap();
    assert_grounded(input);
    let evidence: Value = serde_json::from_str(input).unwrap();
    assert_eq!(
        evidence["earlier_dialogue"].as_array().unwrap().len(),
        history
    );
}

#[test]
fn removed_models_and_catalog_errors_stop_before_sending_paper_text() {
    let stale = json_response(200, json!({"data": [{"id": "deepseek-flash"}]}));
    let error = |status| json_response(status, json!({"error": {"message": KEY}}));

    for (response, expected) in [
        (stale, AssistantError::ProviderModel),
        (error(401), AssistantError::ProviderCredentials),
        (error(402), AssistantError::ProviderQuota),
        (error(429), AssistantError::ProviderQuota),
        (error(503), AssistantError::ProviderNetwork),
    ] {
        let (endpoint, requests) = http_fixture(vec![response]);
        assert_failed_question(&endpoint, expected);

        let only = requests.recv_timeout(DEADLINE).unwrap();
        assert!(only.headers.starts_with("get /models "));
        assert!(only.body.is_null());
        assert!(requests.recv_timeout(DEADLINE).is_err());
    }
}

#[test]
fn another_login_during_discovery_prevents_inference() {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::DeepSeek, MODEL);
    let (release, hold) = mpsc::channel();
    let mut response = catalog();
    response.terminal = std::mem::take(&mut response.initial);
    response.hold = Some(hold);

    let (endpoint, requests) = http_fixture(vec![response]);
    let mut assistant = local(&path, &endpoint, &Arc::new(MemoryStore::default()));
    submit_paper_question(&mut assistant);
    let check = requests.recv_timeout(DEADLINE).unwrap();
    assert!(check.headers.starts_with("get /models "));

    stream_profile(directory.path(), Provider::OpenAi, OPENAI_MODEL);
    release.send(()).unwrap();
    assert_failure(&mut assistant, AssistantError::ProviderPreferencesChanged);
}

#[test]
fn substituted_model_cannot_complete_an_answer() {
    let mut response = answer();
    response.initial = response.initial.replace(MODEL, "deepseek-flash");
    let (endpoint, _requests) = http_fixture(vec![catalog(), response]);

    assert_failed_question(&endpoint, AssistantError::ProviderModel);
}

#[test]
fn deepseek_rejects_incomplete_or_invalid_streams() {
    let mut truncated = answer();
    truncated
        .terminal
        .truncate(truncated.terminal.len() - DONE.len());

    for response in [
        truncated,
        sse_response(answer().initial, DONE.into()),
        sse_response(answer().initial, "data: {bad}\n\n".into()),
        sse_response(
            answer().initial,
            sse(vec![chunk("", Some("length"))]) + DONE,
        ),
        sse_response(sse(vec![chunk("  ", Some("stop"))]), DONE.into()),
    ] {
        let (endpoint, _requests) = http_fixture(vec![catalog(), response]);
        assert_failed_question(&endpoint, AssistantError::InvalidReply);
    }
}

fn assert_failed_question(endpoint: &str, expected: AssistantError) {
    let directory = tempfile::tempdir().unwrap();
    let path = stream_profile(directory.path(), Provider::DeepSeek, MODEL);
    let mut assistant = local(&path, endpoint, &Arc::new(MemoryStore::default()));

    submit_paper_question(&mut assistant);
    assert_failure(&mut assistant, expected);
}

fn assert_failure(assistant: &mut Assistant, expected: AssistantError) {
    wait_for(assistant, |app| !app.is_pending(), "DeepSeek failure");

    assert!(
        matches!(assistant.notice(), Some(super::super::Notice::Failed(error)) if error == expected)
    );
    assert!(assistant.turns().is_empty());
    assert!(assistant.pending_answer().is_none());
    assert_eq!(
        assistant.conversation().unwrap().draft,
        "What peak did they measure?"
    );
}
