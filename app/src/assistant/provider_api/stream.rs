use eventsource_stream::{EventStreamError, Eventsource};
use futures_util::{StreamExt, pin_mut};
use reqwest::{Response, header};
use serde_json::Value;

use crate::assistant::AnswerProgress;
use crate::assistant::answer_progress::MAX_ANSWER_BYTES;
use crate::assistant::provider::{Answer, AssistantError, parse_answer};
use crate::assistant::provider_profile::{Profile, Provider};

use super::{check_status, network_error};

pub(super) const CONTENT_TYPE: &str = "text/event-stream";
// Native events wrap each token in JSON. Bound the wire separately from the answer.
const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;

pub(super) async fn read_answer(
    response: Response,
    profile: &Profile,
    progress: &AnswerProgress,
) -> Result<Answer, AssistantError> {
    check_status(response.status())?;
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.split(';').next());
    if !content_type.is_some_and(|value| value.trim().eq_ignore_ascii_case(CONTENT_TYPE)) {
        return Err(AssistantError::InvalidReply);
    }

    let mut remaining = MAX_STREAM_BYTES;
    let chunks = response.bytes_stream().map(|chunk| {
        let chunk = chunk.map_err(network_error)?;
        remaining = remaining
            .checked_sub(chunk.len())
            .ok_or(AssistantError::InvalidReply)?;

        Ok(chunk)
    });
    let events = chunks.eventsource();
    pin_mut!(events);
    let mut deepseek = super::deepseek::Stream::default();
    let mut gemini = String::new();
    let mut anthropic = AnthropicStream::default();

    while let Some(event) = events.next().await {
        let event = event.map_err(|error| match error {
            EventStreamError::Transport(error) => error,
            _ => AssistantError::InvalidReply,
        })?;
        // DeepSeek ends with a non-JSON sentinel after the final JSON chunk.
        if profile.provider == Provider::DeepSeek {
            if let Some(answer) = deepseek.event(&event.data, &profile.model, progress)? {
                return Ok(answer);
            }

            continue;
        }

        let value: Value =
            serde_json::from_str(&event.data).map_err(|_| AssistantError::InvalidReply)?;
        let answer = match profile.provider {
            Provider::OpenAi => openai_event(&value, progress)?,
            Provider::Gemini => super::gemini::event(&value, &mut gemini, progress)?,
            Provider::Anthropic => anthropic.event(&value, progress)?,
            _ => return Err(AssistantError::ProviderDisconnected),
        };

        if let Some(answer) = answer {
            return Ok(answer);
        }
    }

    Err(AssistantError::InvalidReply)
}

fn openai_event(
    event: &Value,
    progress: &AnswerProgress,
) -> Result<Option<Answer>, AssistantError> {
    match event["type"].as_str() {
        Some("response.output_text.delta") => progress.push(required_text(&event["delta"])?)?,
        Some("response.completed") => {
            progress.set_tokens(event["response"]["usage"]["total_tokens"].as_u64());
            return parse_openai_answer(&event["response"]).map(Some);
        }
        Some("response.incomplete" | "response.refusal.delta" | "response.refusal.done") => {
            return Err(AssistantError::InvalidReply);
        }
        Some("response.failed") => return Err(stream_error(&event["response"]["error"])),
        Some("error") => return Err(stream_error(event)),
        _ => {}
    }

    Ok(None)
}

fn parse_openai_answer(response: &Value) -> Result<Answer, AssistantError> {
    if response["status"] != "completed" {
        return Err(AssistantError::InvalidReply);
    }

    let output = response["output"]
        .as_array()
        .ok_or(AssistantError::InvalidReply)?;
    let blocks = output
        .iter()
        .filter(|item| item["type"] == "message")
        .filter_map(|item| item["content"].as_array())
        .flatten();

    let mut text = String::new();
    for block in blocks {
        match block["type"].as_str() {
            Some("refusal") => return Err(AssistantError::InvalidReply),
            Some("output_text") => append_text(&mut text, required_text(&block["text"])?)?,
            _ => {}
        }
    }

    parse_answer(text.as_bytes())
}

#[derive(Default)]
struct AnthropicUsage {
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
}

impl AnthropicUsage {
    fn update(&mut self, usage: &Value) {
        // Deltas repeat cumulative counts. Replace only the fields present in this event.
        for (name, count) in [
            ("input_tokens", &mut self.input),
            ("output_tokens", &mut self.output),
            ("cache_read_input_tokens", &mut self.cache_read),
            ("cache_creation_input_tokens", &mut self.cache_write),
        ] {
            if let Some(value) = usage.get(name) {
                *count = value.as_u64();
            }
        }
    }

    fn total(&self) -> Option<u64> {
        self.input?
            .checked_add(self.output?)?
            .checked_add(self.cache_read?)?
            .checked_add(self.cache_write?)
    }
}

#[derive(Default)]
struct AnthropicStream {
    usage: AnthropicUsage,
    text: String,
    text_block: Option<u64>,
    ended: bool,
}

impl AnthropicStream {
    fn event(
        &mut self,
        event: &Value,
        progress: &AnswerProgress,
    ) -> Result<Option<Answer>, AssistantError> {
        match event["type"].as_str() {
            Some("message_start") => {
                self.usage = AnthropicUsage {
                    cache_read: Some(0),
                    cache_write: Some(0),
                    ..Default::default()
                };
                self.usage.update(&event["message"]["usage"]);
                // The initial output count precedes generation.
                self.usage.output = None;
            }
            Some("content_block_start") if event["content_block"]["type"] == "text" => {
                if self.text_block.is_some() || self.ended {
                    return Err(AssistantError::InvalidReply);
                }

                self.text_block = Some(block_index(event)?);
                self.append(required_text(&event["content_block"]["text"])?, progress)?;
            }
            Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                if self.text_block != Some(block_index(event)?) || self.ended {
                    return Err(AssistantError::InvalidReply);
                }

                self.append(required_text(&event["delta"]["text"])?, progress)?;
            }
            Some("content_block_stop") if self.text_block == Some(block_index(event)?) => {
                self.text_block = None;
            }
            Some("message_delta") => {
                self.usage.update(&event["usage"]);
                if event["delta"]["stop_reason"].is_null() {
                    return Ok(None);
                }

                if self.text_block.is_some() || event["delta"]["stop_reason"] != "end_turn" {
                    return Err(AssistantError::InvalidReply);
                }

                self.ended = true;
            }
            Some("message_stop") if self.ended => {
                progress.set_tokens(self.usage.total());
                return parse_answer(self.text.as_bytes()).map(Some);
            }
            Some("message_stop") => return Err(AssistantError::InvalidReply),
            Some("error") => return Err(stream_error(&event["error"])),
            _ => {}
        }

        Ok(None)
    }

    fn append(&mut self, delta: &str, progress: &AnswerProgress) -> Result<(), AssistantError> {
        append_text(&mut self.text, delta)?;
        progress.push(delta)
    }
}

fn block_index(event: &Value) -> Result<u64, AssistantError> {
    event["index"].as_u64().ok_or(AssistantError::InvalidReply)
}

fn required_text(value: &Value) -> Result<&str, AssistantError> {
    value.as_str().ok_or(AssistantError::InvalidReply)
}

pub(super) fn append_text(text: &mut String, addition: &str) -> Result<(), AssistantError> {
    if text.len() + addition.len() > MAX_ANSWER_BYTES {
        return Err(AssistantError::InvalidReply);
    }

    text.push_str(addition);
    Ok(())
}

pub(super) fn stream_error(error: &Value) -> AssistantError {
    match error["code"].as_str().or_else(|| error["type"].as_str()) {
        Some("invalid_api_key" | "authentication_error" | "permission_error") => {
            AssistantError::ProviderCredentials
        }
        Some(
            "rate_limit_exceeded" | "insufficient_quota" | "rate_limit_error" | "overloaded_error",
        ) => AssistantError::ProviderQuota,
        Some("model_not_found" | "not_found_error" | "invalid_request_error") => {
            AssistantError::ProviderModel
        }
        _ => AssistantError::ProviderNetwork,
    }
}
