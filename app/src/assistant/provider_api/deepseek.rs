use serde_json::{Value, json};

use super::{
    Answer, AnswerProgress, AssistantError, AssistantPrompt, MAX_OUTPUT_TOKENS, answer_schema,
};
use crate::assistant::provider::parse_answer;

// Retired names may still be accepted and routed to a different model.
pub(super) const MODELS: &[(&str, &str)] = &[
    ("deepseek-flash", "DeepSeek Flash"),
    ("deepseek-v4-pro", "DeepSeek V4 Pro"),
];

pub(super) fn request(model: &str, prompt: &AssistantPrompt) -> Value {
    // JSON mode guarantees syntax only. Ask for the same structure we validate locally.
    let instructions = format!(
        "{}\n\nReturn only a JSON object matching this schema: {}",
        prompt.instructions,
        answer_schema()
    );

    json!({
        "model": model,
        "stream": true,
        "thinking": {"type": "disabled"},
        "max_tokens": MAX_OUTPUT_TOKENS,
        "response_format": {"type": "json_object"},
        "messages": [
            {"role": "system", "content": instructions},
            {"role": "user", "content": prompt.input}
        ]
    })
}

#[derive(Default)]
pub(super) struct Stream {
    text: String,
    stopped: bool,
}

impl Stream {
    pub(super) fn event(
        &mut self,
        data: &str,
        model: &str,
        progress: &AnswerProgress,
    ) -> Result<Option<Answer>, AssistantError> {
        if data == "[DONE]" && self.stopped {
            return parse_answer(self.text.as_bytes()).map(Some);
        }

        if self.stopped {
            return Err(AssistantError::InvalidReply);
        }

        let event: Value = serde_json::from_str(data).map_err(|_| AssistantError::InvalidReply)?;
        if !event["error"].is_null() {
            return Err(super::stream::stream_error(&event["error"]));
        }

        if event["model"] != model {
            return Err(AssistantError::ProviderModel);
        }

        let Some([choice]) = event["choices"].as_array().map(Vec::as_slice) else {
            return Err(AssistantError::InvalidReply);
        };

        let delta = &choice["delta"];
        if choice["index"] != 0 || !delta.is_object() || !delta["tool_calls"].is_null() {
            return Err(AssistantError::InvalidReply);
        }

        match choice.get("finish_reason") {
            Some(Value::Null) => {}
            Some(reason) if reason == "stop" => self.stopped = true,
            _ => return Err(AssistantError::InvalidReply),
        }

        if !delta["content"].is_null() {
            let text = delta["content"]
                .as_str()
                .ok_or(AssistantError::InvalidReply)?;
            super::stream::append_text(&mut self.text, text)?;
            progress.push(text)?;
        }

        Ok(None)
    }
}
