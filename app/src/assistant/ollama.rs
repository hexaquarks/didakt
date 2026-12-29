use std::fs::File;
use std::future::poll_fn;
use std::pin::pin;
use std::time::Duration;

use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};

use super::provider::{answer_schema, parse_answer};
use super::provider_profile::MAX_MODEL_BYTES;
use super::{Answer, AnswerProgress, AssistantError, AssistantPrompt};

#[cfg(test)]
mod tests;

const OLLAMA_PORT: u16 = 11434;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(75);
const MAX_METADATA_BYTES: usize = 4 * 1024 * 1024;
const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn valid_model(model: &str) -> bool {
    if model.len() > MAX_MODEL_BYTES {
        return false;
    }

    let (name, tag) = model.split_once(':').unwrap_or((model, "latest"));
    let tag = tag.to_ascii_lowercase();

    name.split('/').all(valid_component)
        && valid_component(&tag)
        && !matches!(tag.as_str(), "local" | "cloud")
        && !tag.ends_with("-cloud")
}

fn valid_component(part: &str) -> bool {
    part.starts_with(|c: char| c.is_ascii_alphanumeric())
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
}

pub(super) async fn discover(
    admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
) -> Result<Vec<String>, AssistantError> {
    let ollama = Ollama::new(OLLAMA_PORT)?;
    tokio::time::timeout(DISCOVERY_TIMEOUT, ollama.models(admit_request))
        .await
        .map_err(|_| AssistantError::ProviderTimeout)?
}

pub(super) async fn answer(
    model: &str,
    prompt: &AssistantPrompt,
    progress: AnswerProgress,
    admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
) -> Result<Answer, AssistantError> {
    let ollama = Ollama::new(OLLAMA_PORT)?;
    ollama.chat(model, prompt, progress, admit_request).await
}

struct Ollama {
    client: Client,
    api: String,
}

impl Ollama {
    fn new(port: u16) -> Result<Self, AssistantError> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(ANSWER_TIMEOUT)
            .build()
            .map_err(network_error)?;

        Ok(Self {
            client,
            api: format!("http://127.0.0.1:{port}/api"),
        })
    }

    async fn models(
        &self,
        admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<Vec<String>, AssistantError> {
        let request = self.client.get(format!("{}/tags", self.api));
        let response = send(request, &admit_request, AssistantError::InvalidReply).await?;
        let catalog = metadata(response).await?;
        let entries = catalog["models"]
            .as_array()
            .ok_or(AssistantError::InvalidReply)?;

        let mut models = Vec::new();
        for entry in entries {
            let Some(name) = entry["model"].as_str() else {
                continue;
            };

            if valid_model(name) && !remote(entry) && self.can_chat(name, &admit_request).await? {
                models.push(name.to_owned());
            }
        }

        models.sort_unstable();
        models.dedup();
        if models.is_empty() {
            return Err(AssistantError::OllamaNoModels);
        }

        Ok(models)
    }

    async fn can_chat(
        &self,
        model: &str,
        admit_request: impl FnOnce() -> Result<Option<File>, AssistantError>,
    ) -> Result<bool, AssistantError> {
        let request = self
            .client
            .post(format!("{}/show", self.api))
            .json(&json!({"model": format!("{model}:local")}));

        let response = match send(request, admit_request, AssistantError::InvalidReply).await {
            Err(AssistantError::ProviderModel) => return Ok(false),
            result => result?,
        };

        let info = metadata(response).await?;
        let completion = info["capabilities"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item == "completion"));

        Ok(completion && !remote(&info))
    }

    async fn chat(
        &self,
        model: &str,
        prompt: &AssistantPrompt,
        progress: AnswerProgress,
        admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
    ) -> Result<Answer, AssistantError> {
        if !valid_model(model) || !self.can_chat(model, &admit_request).await? {
            return Err(AssistantError::ProviderModel);
        }

        // An alias can change after /show. Ollama enforces :local again at inference.
        let request = self.client.post(format!("{}/chat", self.api)).json(&json!({
            "model": format!("{model}:local"),
            "messages": [
                {"role": "system", "content": prompt.instructions},
                {"role": "user", "content": prompt.input}
            ],
            "format": answer_schema(),
            "stream": true
        }));

        // A running daemon can fail to load the selected model during inference.
        let response = send(request, admit_request, AssistantError::ProviderModel).await?;
        read_answer(response, progress).await
    }
}

fn remote(info: &Value) -> bool {
    info.get("remote_host").is_some() || info.get("remote_model").is_some()
}

async fn send(
    request: RequestBuilder,
    admit_request: impl FnOnce() -> Result<Option<File>, AssistantError>,
    server_error: AssistantError,
) -> Result<Response, AssistantError> {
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
        StatusCode::OK => Ok(response),
        StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST => Err(AssistantError::ProviderModel),
        StatusCode::INTERNAL_SERVER_ERROR => Err(server_error),
        _ => Err(AssistantError::OllamaUnavailable),
    }
}

fn network_error(error: reqwest::Error) -> AssistantError {
    if error.is_timeout() {
        AssistantError::ProviderTimeout
    } else {
        AssistantError::OllamaUnavailable
    }
}

async fn metadata(mut response: Response) -> Result<Value, AssistantError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len() + chunk.len() > MAX_METADATA_BYTES {
            return Err(AssistantError::InvalidReply);
        }

        bytes.extend_from_slice(&chunk);
    }

    serde_json::from_slice(&bytes).map_err(|_| AssistantError::InvalidReply)
}

async fn read_answer(
    mut response: Response,
    progress: AnswerProgress,
) -> Result<Answer, AssistantError> {
    let mut remaining = MAX_STREAM_BYTES;
    let mut line = Vec::new();
    let mut text = String::new();

    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        remaining = remaining
            .checked_sub(chunk.len())
            .ok_or(AssistantError::InvalidReply)?;

        // Network chunks can split a UTF-8 character or contain several NDJSON records.
        for part in chunk.split_inclusive(|byte| *byte == b'\n') {
            line.extend_from_slice(part);
            if !line.ends_with(b"\n") {
                continue;
            }

            let event: Value =
                serde_json::from_slice(&line).map_err(|_| AssistantError::InvalidReply)?;
            line.clear();

            if event.get("error").is_some() || remote(&event) {
                return Err(AssistantError::InvalidReply);
            }

            let delta = event["message"]["content"]
                .as_str()
                .ok_or(AssistantError::InvalidReply)?;
            let done = event["done"]
                .as_bool()
                .ok_or(AssistantError::InvalidReply)?;

            progress.push(delta)?;
            text.push_str(delta);

            if done {
                if event["done_reason"] == "length" {
                    return Err(AssistantError::InvalidReply);
                }

                let tokens = event["prompt_eval_count"]
                    .as_u64()
                    .zip(event["eval_count"].as_u64())
                    .and_then(|(prompt, generated)| prompt.checked_add(generated));
                progress.set_tokens(tokens);

                return parse_answer(text.as_bytes());
            }
        }
    }

    Err(AssistantError::InvalidReply)
}
