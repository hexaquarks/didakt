use std::fs::File;

use reqwest::{Client, Response, StatusCode, header::HeaderMap};
use serde_json::{Value, json};

use super::{
    Answer, AnswerProgress, AssistantError, AssistantPrompt, MAX_CATALOG_BYTES, MAX_CATALOG_PAGES,
    MAX_OUTPUT_TOKENS, answer_schema, read_body, read_json, send_request,
};
use crate::assistant::provider::parse_answer;

// Only offer text models supporting structured output, even when the key also
// lists media generators with the same generateContent method.
pub(super) const MODELS: &[(&str, &str)] = &[
    ("gemini-4-neon", "Gemini Neon"),
    ("gemini-4-carbon", "Gemini Carbon"),
    ("gemini-4-hydrogen", "Gemini Hydrogen"),
    ("gemini-3.8-flash", "Gemini 3.8 Flash"),
    ("gemini-3.5-flash", "Gemini 3.5 Flash"),
    ("gemini-3.5-flash-lite", "Gemini 3.5 Flash Lite"),
    ("gemini-2.5-flash", "Gemini 2.5 Flash"),
    ("gemini-2.5-flash-lite", "Gemini 2.5 Flash Lite"),
    ("gemini-2.5-pro", "Gemini 2.5 Pro"),
];

pub(super) async fn models(
    client: Client,
    endpoint: &str,
    headers: HeaderMap,
    admit_request: impl Fn() -> Result<Option<File>, AssistantError>,
) -> Result<Vec<String>, AssistantError> {
    let mut ids = Vec::new();
    let mut cursor = String::new();
    let mut remaining = MAX_CATALOG_BYTES;

    for _ in 0..MAX_CATALOG_PAGES {
        let mut request = client.get(endpoint).headers(headers.clone());
        if !cursor.is_empty() {
            request = request.query(&[("pageToken", &cursor)]);
        }

        let response = send_request(request, &admit_request).await?;
        let page = read_json(check_response(response).await?, &mut remaining).await?;
        if let Some(models) = page["models"].as_array() {
            ids.extend(models.iter().filter_map(generation_model));
        }

        match page["nextPageToken"].as_str() {
            None | Some("") => return Ok(ids),
            Some(next) if next != cursor => cursor = next.to_owned(),
            _ => return Err(AssistantError::InvalidReply),
        }
    }

    Err(AssistantError::InvalidReply)
}

fn generation_model(model: &Value) -> Option<String> {
    let methods = model["supportedGenerationMethods"].as_array()?;
    if !methods.iter().any(|method| method == "generateContent") {
        return None;
    }

    Some(model["name"].as_str()?.strip_prefix("models/")?.to_owned())
}

pub(super) fn request(
    model: &str,
    prompt: &AssistantPrompt,
) -> Result<(String, Value), AssistantError> {
    if !MODELS.iter().any(|(id, _)| *id == model) {
        return Err(AssistantError::ProviderModel);
    }

    let path = format!("models/{model}:streamGenerateContent?alt=sse");
    let payload = json!({
        "systemInstruction": {"parts": [{"text": prompt.instructions}]},
        "contents": [{"role": "user", "parts": [{"text": prompt.input}]}],
        "generationConfig": {
            "maxOutputTokens": MAX_OUTPUT_TOKENS,
            "responseMimeType": "application/json",
            "responseJsonSchema": answer_schema()
        }
    });

    Ok((path, payload))
}

// Google can report invalid keys as HTTP 400. Inspect only machine-readable
// reasons and never forward a response message that could contain credentials.
pub(super) async fn check_response(response: Response) -> Result<Response, AssistantError> {
    match response.status() {
        StatusCode::PAYMENT_REQUIRED => Err(AssistantError::ProviderQuota),
        StatusCode::BAD_REQUEST => {
            let mut remaining = MAX_CATALOG_BYTES;
            let body = read_body(response, &mut remaining).await?;
            let details = body["error"]["details"].as_array();
            if details
                .is_some_and(|items| items.iter().any(|item| item["reason"] == "API_KEY_INVALID"))
            {
                return Err(AssistantError::ProviderCredentials);
            }

            Err(AssistantError::ProviderModel)
        }
        _ => Ok(response),
    }
}

pub(super) fn event(
    event: &Value,
    text: &mut String,
    progress: &AnswerProgress,
) -> Result<Option<Answer>, AssistantError> {
    if let Some(status) = event["error"]["status"].as_str() {
        return Err(match status {
            "RESOURCE_EXHAUSTED" => AssistantError::ProviderQuota,
            "UNAUTHENTICATED" | "PERMISSION_DENIED" => AssistantError::ProviderCredentials,
            _ => AssistantError::ProviderNetwork,
        });
    }

    let candidate = &event["candidates"][0];
    if candidate.is_null() || !event["promptFeedback"]["blockReason"].is_null() {
        return Err(AssistantError::InvalidReply);
    }

    if let Some(parts) = candidate["content"]["parts"].as_array() {
        for part in parts {
            if part["thought"] == true {
                continue;
            }

            if let Some(delta) = part["text"].as_str() {
                progress.push(delta)?;
                text.push_str(delta);
            }
        }
    }

    match candidate["finishReason"].as_str() {
        None => Ok(None),
        Some("STOP") => {
            progress.set_tokens(event["usageMetadata"]["totalTokenCount"].as_u64());
            parse_answer(text.as_bytes()).map(Some)
        }
        _ => Err(AssistantError::InvalidReply),
    }
}
