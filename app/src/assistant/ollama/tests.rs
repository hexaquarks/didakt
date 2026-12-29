use std::cell::Cell;

use futures_util::future::join;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use super::*;
use crate::assistant::Provider;
use crate::assistant::prompt::PromptKind;
use crate::assistant::provider_profile::Profile;
use crate::assistant::provider_settings::ProviderBackends;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const STALLED_REQUEST_TIMEOUT: Duration = Duration::from_millis(50);
const LOCAL: &str = r#"{"capabilities":["completion"]}"#;
const MODEL: &str = "lab/reader:7b";

#[test]
fn persisted_ids_exclude_source_selectors_cloud_tags_and_urls() {
    assert!(valid_model(MODEL));
    assert!(valid_model("llama3.2:1b-instruct-q4_K_M"));

    for invalid in [
        "",
        "a:",
        "a:local",
        "a:Cloud",
        "a:7b-CLOUD",
        "a:7b:cloud",
        "https://example.org/model",
        "../reader",
        "reader\n",
        "a@host",
        &"a".repeat(MAX_MODEL_BYTES + 1),
    ] {
        assert!(!valid_model(invalid), "{invalid:?}");
    }
}

#[test]
fn saved_local_profile_requires_a_plain_model_id() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let profile = Profile::new(Provider::Ollama, MODEL);
    profile.stage(&path).unwrap().persist(&path).unwrap();

    let saved = Profile::load(&path).unwrap();
    assert_eq!(saved, profile);
    assert_eq!(saved.provider.label(), "Ollama (local)");
    assert_eq!(saved.provider.key_variable(), None);

    let cloud = Profile::new(Provider::Ollama, "reader:cloud");
    assert!(matches!(
        cloud.stage(&path),
        Err(AssistantError::ProviderPreferences)
    ));
}

#[test]
fn discovery_and_answers_stop_before_dispatch_when_preferences_change() {
    run(async {
        let changed = || Err(AssistantError::ProviderPreferencesChanged);
        let models = discover(changed).await;
        assert_eq!(
            models.unwrap_err(),
            AssistantError::ProviderPreferencesChanged
        );

        let (progress, _) = AnswerProgress::channel();
        let result = answer(MODEL, &prompt(), progress, changed).await;
        assert_eq!(
            result.unwrap_err(),
            AssistantError::ProviderPreferencesChanged
        );
    });
}

#[test]
fn backend_rejects_a_cloud_selector_without_requesting_credentials() {
    run(async {
        let backends = ProviderBackends {
            environment: |_| panic!("Ollama does not use API keys"),
            ..ProviderBackends::default()
        };
        let profile = Profile::new(Provider::Ollama, "reader:cloud");
        let (progress, _) = AnswerProgress::channel();

        let result = backends.answer(profile, &prompt(), None, progress).await;
        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
    });
}

#[test]
fn connection_loss_and_timeout_have_distinct_recovery_messages() {
    run(async {
        let (ollama, server) = fixture().await;
        let disconnect = async {
            let (connection, _) = server.0.accept().await.unwrap();
            drop(connection);
        };
        let (models, ()) = join(ollama.models(|| Ok(None)), disconnect).await;
        let error = models.unwrap_err();
        assert_eq!(error, AssistantError::OllamaUnavailable);
        assert!(error.to_string().contains("Start Ollama"));

        // The listener remains open but never answers the next request.
        let request = ollama
            .client
            .get(format!("{}/tags", ollama.api))
            .timeout(STALLED_REQUEST_TIMEOUT);
        let error = send(request, || Ok(None), AssistantError::InvalidReply)
            .await
            .unwrap_err();
        assert_eq!(error, AssistantError::ProviderTimeout);
    });
}

#[test]
fn discovery_server_errors_allow_retry_without_hiding_installed_models() {
    run(async {
        let (ollama, server) = fixture().await;
        let catalog = json!({"models": [{"model": MODEL}]}).to_string();
        let failure = "500 Internal Server Error";
        let diagnostic = "private diagnostic";

        let (result, _) = join(
            ollama.models(|| Ok(None)),
            server.respond("GET /api/tags", failure, diagnostic),
        )
        .await;
        assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);

        let (result, ()) = join(ollama.models(|| Ok(None)), async {
            server.respond("GET /api/tags", "200 OK", &catalog).await;
            server.respond("POST /api/show", failure, diagnostic).await;
        })
        .await;
        assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);

        let (models, ()) = join(ollama.models(|| Ok(None)), async {
            server.respond("GET /api/tags", "200 OK", &catalog).await;
            server.show(LOCAL).await;
        })
        .await;
        assert_eq!(models.unwrap(), [MODEL]);
    });
}

#[test]
fn model_load_failure_does_not_suggest_starting_a_running_daemon() {
    run(async {
        let (ollama, server) = fixture().await;
        let prompt = prompt();
        let (progress, _) = AnswerProgress::channel();
        let chat = ollama.chat(MODEL, &prompt, progress, || Ok(None));
        let serve = async {
            server.show(LOCAL).await;
            server
                .respond(
                    "POST /api/chat",
                    "500 Internal Server Error",
                    "private diagnostic",
                )
                .await;
        };

        let (result, ()) = join(chat, serve).await;
        let error = result.unwrap_err();
        assert_eq!(error, AssistantError::ProviderModel);
        assert!(error.to_string().contains("/model"));
        assert!(!error.to_string().contains("private diagnostic"));
    });
}

#[test]
fn discovery_checks_local_completion_support_without_credentials() {
    run(async {
        let (ollama, server) = fixture().await;
        let catalog = json!({"models": [
            {"name": "missing-model-id"},
            {"model": MODEL},
            {"model": "remote:cloud"},
            {"model": "alias", "remote_host": "https://example.org"},
            {"model": "vectors:latest"},
            {"model": "removed:latest"}
        ]});

        let serve = async {
            server
                .respond("GET /api/tags", "200 OK", &catalog.to_string())
                .await;
            let request = server.show(LOCAL).await;
            assert_eq!(request, json!({"model": "lab/reader:7b:local"}));

            server.show(r#"{"capabilities":["embedding"]}"#).await;
            server.respond("POST /api/show", "404 Not Found", "").await;
        };

        let (models, ()) = join(ollama.models(|| Ok(None)), serve).await;
        assert_eq!(models.unwrap(), [MODEL]);
    });
}

#[test]
fn stale_alias_or_changed_profile_stops_before_sending_the_paper() {
    run(async {
        let (ollama, server) = fixture().await;
        let prompt = prompt();
        let (progress, _) = AnswerProgress::channel();

        let alias = r#"{"capabilities":["completion"],"remote_model":"hosted"}"#;

        let chat = ollama.chat(MODEL, &prompt, progress, || Ok(None));
        let (result, _) = join(chat, server.show(alias)).await;
        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);

        let (progress, _) = AnswerProgress::channel();
        let admitted = Cell::new(false);
        let chat = ollama.chat(MODEL, &prompt, progress, || {
            if admitted.replace(true) {
                return Err(AssistantError::ProviderPreferencesChanged);
            }

            Ok(None)
        });

        let (result, _) = join(chat, server.show(LOCAL)).await;
        assert_eq!(
            result.unwrap_err(),
            AssistantError::ProviderPreferencesChanged
        );
    });
}

#[test]
fn chat_streams_structured_text_and_rechecks_local_routing() {
    run(async {
        let (ollama, server) = fixture().await;
        let prompt = prompt();
        let (progress, preview) = AnswerProgress::channel();
        let usage = progress.usage.subscribe();
        let first = r#"{"passages":[{"text":"Ridge"#;
        let last = r#" site","pages":[1]}],"evidence_limit":""}"#;

        let serve = async {
            server.show(LOCAL).await;
            let terminal = json!({
                "message": {"role": "assistant", "content": last},
                "done": true,
                "prompt_eval_count": 12000,
                "eval_count": 400
            });
            let stream = format!("{}{terminal}\n", event(first, false));
            let body = server.respond("POST /api/chat", "200 OK", &stream).await;

            assert_eq!(body["model"], "lab/reader:7b:local");
            assert_eq!(body["stream"], true);
            assert_eq!(body["format"], answer_schema());
            assert_eq!(
                body["messages"],
                json!([
                    {"role": "system", "content": prompt.instructions},
                    {"role": "user", "content": prompt.input}
                ])
            );
        };

        let chat = ollama.chat(MODEL, &prompt, progress, || Ok(None));
        let (result, ()) = join(chat, serve).await;
        assert_eq!(result.unwrap().passages[0].text, "Ridge site");
        assert_eq!(*preview.borrow(), format!("{first}{last}"));

        let backend = ratatui::backend::TestBackend::new(58, 1);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                crate::assistant::panel::draw_chat_status(
                    frame,
                    frame.area(),
                    MODEL,
                    None,
                    *usage.borrow(),
                );
            })
            .unwrap();
        let row = terminal.backend().to_string();
        assert!(row.contains(MODEL) && row.contains("12.4K"), "{row}");
    });
}

#[test]
fn rejects_incomplete_streams_and_recovers_after_failed_discovery() {
    run(async {
        let (ollama, server) = fixture().await;
        let redirect = "307 Temporary Redirect\r\nLocation: /elsewhere";
        let (result, _) = join(
            ollama.models(|| Ok(None)),
            server.respond("GET /api/tags", redirect, ""),
        )
        .await;
        assert_eq!(result.unwrap_err(), AssistantError::OllamaUnavailable);

        let (result, _) = join(
            ollama.models(|| Ok(None)),
            server.respond("GET /api/tags", "200 OK", r#"{"models":[]}"#),
        )
        .await;
        let error = result.unwrap_err();
        assert_eq!(error, AssistantError::OllamaNoModels);
        assert!(
            error
                .to_string()
                .contains("No compatible local Ollama models")
        );

        let prompt = prompt();
        let truncated = json!({
            "message": {"content": ""},
            "done": true,
            "done_reason": "length"
        });

        for stream in [
            event("partial", false),
            "unfinished record".to_owned(),
            format!("{truncated}\n"),
            "{\"error\":\"failed\"}\n".to_owned(),
        ] {
            let (progress, _) = AnswerProgress::channel();
            let chat = ollama.chat(MODEL, &prompt, progress, || Ok(None));
            let (result, ()) = join(chat, async {
                server.show(LOCAL).await;
                server.respond("POST /api/chat", "200 OK", &stream).await;
            })
            .await;
            assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
        }
    });
}

fn prompt() -> AssistantPrompt {
    AssistantPrompt {
        kind: PromptKind::Chat,
        instructions: "Use only the supplied paper.".into(),
        input: "Which site? Page 1: Ridge site.".into(),
        supplied_pages: vec![1],
    }
}

fn event(content: &str, done: bool) -> String {
    let record = json!({"message": {"content": content}, "done": done});
    format!("{record}\n")
}

fn run(test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(TEST_TIMEOUT, test).await.unwrap();
    });
}

struct Server(TcpListener);

async fn fixture() -> (Ollama, Server) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (Ollama::new(port).unwrap(), Server(listener))
}

impl Server {
    async fn show(&self, body: &str) -> Value {
        self.respond("POST /api/show", "200 OK", body).await
    }

    async fn respond(&self, route: &str, status: &str, body: &str) -> Value {
        let (mut socket, _) = self.0.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
        }

        let headers = headers.to_ascii_lowercase();
        assert!(headers.starts_with(&route.to_ascii_lowercase()));
        assert!(!headers.contains("authorization:"));

        let length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |value| value.parse().unwrap());

        let mut request = vec![0; length];
        reader.read_exact(&mut request).await.unwrap();

        let response = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();

        if request.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&request).unwrap()
        }
    }
}
