use std::fs::File;
use std::future::poll_fn;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::time::Duration;

use reqwest::{Client, RequestBuilder, Response, StatusCode, Url};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{Value, json};

use super::provider::{answer_schema, parse_answer};
use super::provider_profile::MAX_MODEL_BYTES;
use super::{Answer, AssistantError, AssistantPrompt};

#[cfg(test)]
mod tests;

const USERNAME: &str = "opencode";
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(75);
const MAX_REGISTRATION_BYTES: u64 = 16 * 1024;
const MAX_REPLY_BYTES: usize = 4 * 1024 * 1024;
const FORMAT_REMINDER: &str =
    "Reply with only the JSON object that matches the schema. Put the whole answer inside it.";

pub(super) fn valid_model(model: &str) -> bool {
    split_model(model).is_some()
}

// Only the first slash separates the provider. OpenRouter IDs contain more of them.
fn split_model(model: &str) -> Option<(&str, &str)> {
    if model.len() > MAX_MODEL_BYTES || !model.bytes().all(|byte| byte.is_ascii_graphic()) {
        return None;
    }

    model
        .split_once('/')
        .filter(|(provider, id)| !provider.is_empty() && !id.is_empty())
}

/// The OpenCode service saves its current address and password in this file.
pub(super) fn registration_path() -> Option<PathBuf> {
    let state = match std::env::var_os("XDG_STATE_HOME") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => std::env::home_dir()?.join(".local/state"),
    };

    Some(state.join("opencode/service.json"))
}

pub(super) async fn discover(
    registration: Option<&Path>,
    admit_request: impl FnOnce() -> Result<Option<File>, AssistantError>,
) -> Result<Vec<String>, AssistantError> {
    let service = OpenCode::open(registration)?;
    let request = service
        .client
        .get(format!("{}/model", service.api))
        .timeout(DISCOVERY_TIMEOUT);
    let catalog = service.send(request, admit_request).await?;
    let entries = catalog["data"]
        .as_array()
        .ok_or(AssistantError::InvalidReply)?;

    let mut models: Vec<_> = entries.iter().filter_map(usable_model).collect();
    models.sort_unstable();
    models.dedup();
    if models.is_empty() {
        return Err(AssistantError::OpenCodeNoModels);
    }

    Ok(models)
}

fn usable_model(entry: &Value) -> Option<String> {
    if entry["enabled"] != true || entry["status"] == "deprecated" {
        return None;
    }

    let provider = entry["providerID"].as_str()?;
    let model = format!("{provider}/{}", entry["id"].as_str()?);

    valid_model(&model).then_some(model)
}

/// Generate without a session, so untrusted paper text cannot reach OpenCode's tools or files.
pub(super) async fn answer(
    registration: Option<&Path>,
    model: &str,
    prompt: &AssistantPrompt,
    admit_request: impl FnOnce() -> Result<Option<File>, AssistantError>,
) -> Result<Answer, AssistantError> {
    let (provider, id) = split_model(model).ok_or(AssistantError::ProviderModel)?;
    let service = OpenCode::open(registration)?;

    // This endpoint takes one string. Label where the instructions end and the paper starts.
    // Repeat the format last, because a question such as "answer in one sentence" can override it.
    let text = format!(
        "{}\n\nReturn only a JSON object matching this schema: {}\n\nJSON input:\n{}\n\n{}",
        prompt.instructions,
        answer_schema(),
        prompt.input,
        FORMAT_REMINDER
    );
    let request = service
        .client
        .post(format!("{}/experimental/generate/text", service.api))
        .json(&json!({
            "prompt": text,
            "model": {"providerID": provider, "id": id}
        }));
    let reply = service.send(request, admit_request).await?;

    // Some models wrap the object in a sentence or a Markdown code fence.
    let text = reply["data"]["text"].as_str().unwrap_or_default();
    let object = text
        .find('{')
        .zip(text.rfind('}'))
        .and_then(|(start, end)| text.get(start..=end))
        .ok_or(AssistantError::InvalidReply)?;

    parse_answer(object.as_bytes())
}

struct OpenCode {
    client: Client,
    api: String,
    password: Option<SecretString>,
}

#[derive(Deserialize)]
struct Registration {
    url: String,
    password: Option<String>,
}

impl OpenCode {
    // The port and password can change with each start, so read them for every operation.
    fn open(registration: Option<&Path>) -> Result<Self, AssistantError> {
        let file = registration
            .and_then(|path| File::open(path).ok())
            .ok_or(AssistantError::OpenCodeUnavailable)?;
        let registration: Registration = serde_json::from_reader(file.take(MAX_REGISTRATION_BYTES))
            .map_err(|_| AssistantError::OpenCodeUnavailable)?;

        // Paper text and the password must stay on this device until OpenCode has them.
        let url = Url::parse(&registration.url)
            .ok()
            .filter(is_loopback)
            .ok_or(AssistantError::OpenCodeUnavailable)?;

        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(ANSWER_TIMEOUT)
            .build()
            .map_err(network_error)?;

        Ok(Self {
            client,
            api: format!("{}/api", url.origin().ascii_serialization()),
            password: registration.password.map(SecretString::from),
        })
    }

    async fn send(
        &self,
        request: RequestBuilder,
        admit_request: impl FnOnce() -> Result<Option<File>, AssistantError>,
    ) -> Result<Value, AssistantError> {
        let request = match &self.password {
            Some(password) => request.basic_auth(USERNAME, Some(password.expose_secret())),
            None => request,
        };

        let mut profile_lock = admit_request()?;
        let mut response = pin!(request.send());

        // Keep admission atomic with the first I/O poll, never with the network wait.
        let response = poll_fn(|context| {
            let result = response.as_mut().poll(context);
            drop(profile_lock.take());
            result
        })
        .await
        .map_err(network_error)?;

        match response.status() {
            StatusCode::OK => read_json(response).await,
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY => {
                Err(AssistantError::ProviderModel)
            }
            StatusCode::BAD_GATEWAY => Err(provider_error(&read_json(response).await?)),
            _ => Err(AssistantError::OpenCodeUnavailable),
        }
    }
}

fn is_loopback(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let address = host.trim_matches(['[', ']']).parse::<IpAddr>();

    url.scheme() == "http" && (host == "localhost" || address.is_ok_and(|ip| ip.is_loopback()))
}

// Read only the machine reason. The message can quote the provider's raw diagnostics.
fn provider_error(error: &Value) -> AssistantError {
    match error["reason"].as_str() {
        Some("authentication") => AssistantError::OpenCodeSignIn,
        Some("rate_limit" | "overloaded") => AssistantError::ProviderQuota,
        _ => AssistantError::ProviderModel,
    }
}

fn network_error(error: reqwest::Error) -> AssistantError {
    if error.is_timeout() {
        AssistantError::ProviderTimeout
    } else {
        AssistantError::OpenCodeUnavailable
    }
}

async fn read_json(mut response: Response) -> Result<Value, AssistantError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len() + chunk.len() > MAX_REPLY_BYTES {
            return Err(AssistantError::InvalidReply);
        }

        bytes.extend_from_slice(&chunk);
    }

    serde_json::from_slice(&bytes).map_err(|_| AssistantError::InvalidReply)
}
