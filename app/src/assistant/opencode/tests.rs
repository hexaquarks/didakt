use futures_util::future::join;
use tempfile::NamedTempFile;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use super::*;
use crate::assistant::Provider;
use crate::assistant::prompt::PromptKind;
use crate::assistant::provider_profile::Profile;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const MODEL: &str = "lab/team/reader:free";
const PASSWORD: &str = "fixture-password";
// "opencode:fixture-password" in Base64.
const CREDENTIALS: &str = "authorization: Basic b3BlbmNvZGU6Zml4dHVyZS1wYXNzd29yZA==";
const ANSWER: &str = r#"{"passages":[{"text":"Ridge site","pages":[1]}],"evidence_limit":""}"#;

#[test]
fn model_ids_keep_the_provider_before_the_first_slash() {
    assert_eq!(split_model(MODEL), Some(("lab", "team/reader:free")));
    assert!(valid_model("openrouter/~lab/reader-latest"));
    assert!(valid_model("cloud/@cf/lab/reader_1.5"));

    for invalid in [
        "",
        "reader",
        "/reader",
        "lab/",
        "lab/reader one",
        "lab/reader\n",
        "lab/réader",
        &format!("lab/{}", "a".repeat(MAX_MODEL_BYTES)),
    ] {
        assert!(!valid_model(invalid), "{invalid:?}");
    }
}

#[test]
fn a_saved_profile_requires_a_provider_and_model_id() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider.json");
    let profile = Profile::new(Provider::OpenCode, MODEL);
    profile.stage(&path).unwrap().persist(&path).unwrap();
    assert_eq!(Profile::load(&path).unwrap(), profile);

    let incomplete = Profile::new(Provider::OpenCode, "reader");
    assert!(matches!(
        incomplete.stage(&path),
        Err(AssistantError::ProviderPreferences)
    ));
}

#[test]
fn discovery_lists_enabled_models_and_hides_deprecated_ones() {
    run(async {
        let server = Server::start().await;
        let catalog = json!({"data": [
            {"providerID": "lab", "id": "team/reader:free", "enabled": true, "status": "active"},
            {"providerID": "archive", "id": "scholar", "enabled": true, "status": "beta"},
            {"providerID": "archive", "id": "old", "enabled": true, "status": "deprecated"},
            {"providerID": "archive", "id": "off", "enabled": false, "status": "active"},
            {"providerID": "archive", "id": "not valid", "enabled": true, "status": "active"},
            {"providerID": "archive"}
        ]});

        let (models, request) = join(
            discover(server.path(), || Ok(None)),
            server.respond("200 OK", &catalog.to_string()),
        )
        .await;
        assert_eq!(models.unwrap(), ["archive/scholar", MODEL]);
        assert!(request.headers.starts_with("GET /api/model HTTP/1.1"));
        assert!(request.headers.contains(CREDENTIALS));

        let (models, _) = join(
            discover(server.path(), || Ok(None)),
            server.respond("200 OK", r#"{"data":[]}"#),
        )
        .await;
        assert_eq!(models.unwrap_err(), AssistantError::OpenCodeNoModels);

        let (models, _) = join(
            discover(server.path(), || Ok(None)),
            server.respond("200 OK", "{}"),
        )
        .await;
        assert_eq!(models.unwrap_err(), AssistantError::InvalidReply);
    });
}

#[test]
fn answers_send_one_labeled_prompt_and_unwrap_the_json_reply() {
    run(async {
        let server = Server::start().await;
        let fenced = format!("Here is the answer:\n```json\n{ANSWER}\n```");

        for text in [ANSWER, &fenced] {
            let (answer, request) = server.answer("200 OK", &reply(text)).await;
            assert_eq!(answer.unwrap().passages[0].text, "Ridge site");

            let route = "POST /api/experimental/generate/text HTTP/1.1";
            assert!(request.headers.starts_with(route));
            assert!(request.headers.contains(CREDENTIALS));
            assert_eq!(
                request.body["model"],
                json!({"providerID": "lab", "id": "team/reader:free"})
            );

            let prompt = request.body["prompt"].as_str().unwrap();
            let (instructions, input) = prompt.split_once("\n\nJSON input:\n").unwrap();
            assert!(instructions.starts_with("Use only the supplied paper."));
            assert!(instructions.contains(&answer_schema().to_string()));
            let (input, reminder) = input.split_once("\n\n").unwrap();
            assert_eq!(input, "Which site? Page 1: Ridge site.");
            assert_eq!(reminder, FORMAT_REMINDER);
        }

        for text in ["", "No JSON here.", "} reversed {", "{\"passages\":"] {
            let (answer, _) = server.answer("200 OK", &reply(text)).await;
            assert_eq!(answer.unwrap_err(), AssistantError::InvalidReply);
        }

        let oversize = " ".repeat(MAX_REPLY_BYTES + 1);
        let (answer, _) = server.answer("200 OK", &oversize).await;
        assert_eq!(answer.unwrap_err(), AssistantError::InvalidReply);
    });
}

#[test]
fn a_service_without_a_password_receives_no_credentials() {
    run(async {
        let mut server = Server::start().await;
        server.registration = registration(&json!({"url": server.url()}));

        let (answer, request) = server.answer("200 OK", &reply(ANSWER)).await;
        assert!(answer.is_ok());
        assert!(
            !request
                .headers
                .to_ascii_lowercase()
                .contains("authorization:")
        );
    });
}

#[test]
fn failures_name_the_next_step_without_repeating_diagnostics() {
    run(async {
        let server = Server::start().await;
        let failure = |reason: &str| {
            json!({
                "_tag": "ProviderRequestError",
                "reason": reason,
                "message": "private diagnostic"
            })
            .to_string()
        };

        for (status, reason, expected, step) in [
            (
                "401 Unauthorized",
                "",
                AssistantError::OpenCodeUnavailable,
                "Start it with opencode",
            ),
            ("404 Not Found", "", AssistantError::ProviderModel, "/model"),
            (
                "422 Unprocessable Entity",
                "",
                AssistantError::ProviderModel,
                "/model",
            ),
            (
                "502 Bad Gateway",
                "authentication",
                AssistantError::OpenCodeSignIn,
                "Sign in",
            ),
            (
                "502 Bad Gateway",
                "rate_limit",
                AssistantError::ProviderQuota,
                "retry later",
            ),
            (
                "502 Bad Gateway",
                "overloaded",
                AssistantError::ProviderQuota,
                "retry later",
            ),
            (
                "502 Bad Gateway",
                "content_filter",
                AssistantError::ProviderModel,
                "/model",
            ),
            (
                "502 Bad Gateway",
                "invalid_request",
                AssistantError::ProviderModel,
                "/model",
            ),
            (
                "502 Bad Gateway",
                "provider",
                AssistantError::ProviderModel,
                "/model",
            ),
            (
                "503 Service Unavailable",
                "",
                AssistantError::OpenCodeUnavailable,
                "Start it with opencode",
            ),
            (
                "307 Temporary Redirect\r\nLocation: /elsewhere",
                "",
                AssistantError::OpenCodeUnavailable,
                "Start it with opencode",
            ),
        ] {
            let (answer, _) = server.answer(status, &failure(reason)).await;
            let error = answer.unwrap_err();
            assert_eq!(error, expected, "{status} {reason}");
            assert!(error.to_string().contains(step), "{error}");
        }
    });
}

#[test]
fn missing_stopped_and_stalled_services_have_distinct_errors() {
    run(async {
        let missing = Path::new("missing/service.json");
        for path in [None, Some(missing)] {
            let error = discover(path, || Ok(None)).await.unwrap_err();
            assert_eq!(error, AssistantError::OpenCodeUnavailable);
        }

        // The listener stays open but never answers.
        let server = Server::start().await;
        let service = OpenCode::open(server.path()).unwrap();
        let request = service
            .client
            .get(&service.api)
            .timeout(Duration::from_millis(50));
        let error = service.send(request, || Ok(None)).await.unwrap_err();
        assert_eq!(error, AssistantError::ProviderTimeout);

        // The registration outlives a stopped service.
        let Server {
            listener,
            registration,
        } = server;
        drop(listener);
        let error = discover(Some(registration.path()), || Ok(None)).await;
        assert_eq!(error.unwrap_err(), AssistantError::OpenCodeUnavailable);
    });
}

#[test]
fn only_plain_http_on_this_device_can_receive_the_paper() {
    let open = |url: &str| {
        let file = registration(&json!({"url": url, "password": PASSWORD}));
        OpenCode::open(Some(file.path())).map(|service| service.api)
    };

    for (url, api) in [
        ("http://127.0.0.1:4096", "http://127.0.0.1:4096/api"),
        ("http://localhost:4096/", "http://localhost:4096/api"),
        ("http://[::1]:4096", "http://[::1]:4096/api"),
    ] {
        assert_eq!(open(url).unwrap(), api);
    }

    for url in [
        "",
        "not a url",
        "https://127.0.0.1:4096",
        "http://192.168.1.10:4096",
        "http://0.0.0.0:4096",
        "http://example.org",
        "http://localhost.example.org",
        "http://127.0.0.1:4096@example.org",
        "file:///127.0.0.1",
    ] {
        let error = open(url).unwrap_err();
        assert_eq!(error, AssistantError::OpenCodeUnavailable, "{url}");
        assert!(!error.to_string().contains(PASSWORD));
    }
}

#[test]
fn a_changed_profile_or_invalid_model_sends_nothing() {
    run(async {
        let server = Server::start().await;
        let changed = || Err(AssistantError::ProviderPreferencesChanged);

        let models = discover(server.path(), changed).await;
        assert_eq!(
            models.unwrap_err(),
            AssistantError::ProviderPreferencesChanged
        );

        let answer = super::answer(server.path(), MODEL, &prompt(), changed).await;
        assert_eq!(
            answer.unwrap_err(),
            AssistantError::ProviderPreferencesChanged
        );

        let answer = super::answer(server.path(), "reader", &prompt(), || Ok(None)).await;
        assert_eq!(answer.unwrap_err(), AssistantError::ProviderModel);

        let idle = tokio::time::timeout(Duration::from_millis(50), server.listener.accept());
        assert!(idle.await.is_err());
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

fn reply(text: &str) -> String {
    json!({"data": {"text": text}}).to_string()
}

fn registration(contents: &Value) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    std::fs::write(file.path(), contents.to_string()).unwrap();
    file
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

struct Server {
    listener: TcpListener,
    registration: NamedTempFile,
}

struct Request {
    headers: String,
    body: Value,
}

impl Server {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());

        Self {
            listener,
            registration: registration(&json!({"url": url, "password": PASSWORD})),
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.listener.local_addr().unwrap())
    }

    fn path(&self) -> Option<&Path> {
        Some(self.registration.path())
    }

    async fn answer(&self, status: &str, body: &str) -> (Result<Answer, AssistantError>, Request) {
        let prompt = prompt();
        let answer = super::answer(self.path(), MODEL, &prompt, || Ok(None));

        join(answer, self.respond(status, body)).await
    }

    async fn respond(&self, status: &str, body: &str) -> Request {
        let (mut socket, _) = self.listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
        }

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
        // The client stops reading a reply once it passes the size limit.
        let _ = socket.write_all(response.as_bytes()).await;

        Request {
            headers,
            body: serde_json::from_slice(&request).unwrap_or_default(),
        }
    }
}
