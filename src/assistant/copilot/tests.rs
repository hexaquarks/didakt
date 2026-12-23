use serde_json::{Value, json};

use super::*;

const MODEL: &str = "test-model.1";
const LOGIN: &str = "test-reader";
const REQUEST: &str = "question";
const MESSAGE: &str = "response";

fn auth() -> Value {
    json!({
        "isAuthenticated": true,
        "authType": "user",
        "host": "https://github.com",
        "login": "Test-Reader"
    })
}

#[test]
fn only_the_selected_github_user_can_continue() {
    let status = serde_json::from_value(auth()).unwrap();
    assert_eq!(github_login(status, Some(LOGIN)).unwrap(), LOGIN);

    for (field, value) in [
        ("login", json!("other")),
        ("host", json!("github.com.example.org")),
        ("isAuthenticated", json!(false)),
        ("authType", json!("env")),
        ("authType", json!("api-key")),
        ("login", Value::Null),
        ("host", Value::Null),
    ] {
        let mut status = auth();
        status[field] = value;
        let status = serde_json::from_value(status).unwrap();

        assert_eq!(
            github_login(status, Some(LOGIN)),
            Err(AssistantError::CopilotLogin)
        );
    }
}

#[test]
fn session_must_independently_confirm_the_selected_user() {
    let runtime = serde_json::from_value(auth()).unwrap();
    let account = github_login(runtime, Some(LOGIN)).unwrap();

    let session = serde_json::from_value(auth()).unwrap();
    verify_session(session, &account).unwrap();

    for (field, value) in [
        ("login", json!("other")),
        ("host", json!("enterprise.example")),
        ("isAuthenticated", json!(false)),
        ("authType", json!("env")),
        ("hasGitHubToken", json!(false)),
    ] {
        let mut status = auth();
        status[field] = value;
        let session = serde_json::from_value(status).unwrap();

        assert_eq!(
            verify_session(session, &account),
            Err(AssistantError::CopilotLogin)
        );
    }
}

#[test]
fn profile_values_are_safe_to_display_and_name_an_explicit_model() {
    assert!(valid_account(&"a".repeat(MAX_LOGIN_BYTES)));
    assert!(!valid_account(&"a".repeat(MAX_LOGIN_BYTES + 1)));
    for invalid in [
        "",
        "test\nreader",
        "-reader",
        "reader-",
        "MixedCase",
        "test.reader",
    ] {
        assert!(!valid_account(invalid));
    }

    assert!(valid_model(AUTO));
    assert!(valid_model("test-01.example_v2"));
    assert!(!valid_model(&"a".repeat(MAX_MODEL_BYTES + 1)));
    for invalid in [
        "",
        "AUTO",
        "Auto",
        "-model",
        "model/path",
        "model\u{1b}",
        "model:latest",
    ] {
        assert!(!valid_model(invalid));
    }
}

fn catalog_entry(id: &str) -> Value {
    json!({
        "id": id,
        "name": id,
        "capabilities": {},
        "provider": {"id": "github", "kind": "copilot", "label": "Copilot"}
    })
}

fn catalog(list: Vec<Value>) -> SessionModelList {
    SessionModelList {
        list,
        ..Default::default()
    }
}

#[test]
fn auto_requires_an_explicit_offer_from_copilot() {
    let offered = session_models(catalog(vec![catalog_entry(AUTO)])).unwrap();
    assert_eq!(offered[0].id, AUTO);
    assert!(!offered[0].matches_current(Some(AUTO), None));

    let metadata = json!({
        "list": [],
        "providers": [{"id": "github", "kind": "copilot", "label": "Copilot", "ordering": 0}],
        "auto": {
            "providerId": "github",
            "defaultTier": "standard",
            "tiers": [{
                "id": "standard",
                "type": "auto",
                "displayName": "Standard",
                "description": "Automatic selection",
                "status": {"enabled": true}
            }]
        }
    });
    let choices = session_models(serde_json::from_value(metadata.clone()).unwrap()).unwrap();
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].id, AUTO);
    assert_eq!(choices[0].provider, "github");
    assert!(choices[0].matches_current(Some(AUTO), None));
    assert!(choices[0].matches_current(Some(AUTO), Some("github")));
    assert!(!choices[0].matches_current(Some(AUTO), Some("custom")));
    assert!(!choices[0].matches_current(Some(MODEL), None));
    assert!(!choices[0].matches_current(None, None));

    let mut multiple = metadata.clone();
    let other = json!({
        "id": "other",
        "kind": "copilot",
        "label": "Other",
        "ordering": 1
    });
    multiple["providers"].as_array_mut().unwrap().push(other);
    let choices = session_models(serde_json::from_value(multiple).unwrap()).unwrap();
    assert!(!choices[0].matches_current(Some(AUTO), None));
    assert!(choices[0].matches_current(Some(AUTO), Some("github")));

    let mut blocked = catalog_entry(AUTO);
    blocked["policy"] = json!({"state": "disabled"});
    for (path, value) in [
        ("/list", json!([blocked])),
        ("/providers", json!([])),
        ("/auto/providerId", json!("other")),
        ("/auto/defaultTier", json!("unknown")),
        ("/auto/tiers/0/status", json!({"enabled": false})),
        (
            "/auto/tiers/0/status",
            json!({"enabled": true, "pickerVisible": false}),
        ),
    ] {
        let mut rejected = metadata.clone();
        *rejected.pointer_mut(path).unwrap() = value;
        let result = session_models(serde_json::from_value(rejected).unwrap());
        assert_eq!(
            result.unwrap_err(),
            AssistantError::NoProviderModels,
            "{path}"
        );
    }
}

#[test]
fn discovery_excludes_disabled_ambiguous_and_non_github_models() {
    let mut models = vec![catalog_entry(MODEL)];
    models.extend([catalog_entry("duplicate"), catalog_entry("duplicate")]);

    for (field, value) in [
        ("policy", json!({"state":"disabled"})),
        ("policy", json!({"state":"unconfigured"})),
        ("warningText", json!({"dataRetention":"consent needed"})),
        (
            "provider",
            json!({"id":"m365", "kind":"loki", "label":"Other"}),
        ),
        ("provider", Value::Null),
        (
            "provider",
            json!({"id": " ", "kind": "copilot", "label": "Copilot"}),
        ),
        ("utility", json!(true)),
    ] {
        let mut entry = catalog_entry(&format!("restricted-{}", models.len()));
        entry[field] = value;
        models.push(entry);
    }

    let eligible = session_models(catalog(models)).unwrap();
    assert_eq!(eligible.len(), 1);
    assert_eq!(eligible[0].id, MODEL);
    assert_eq!(
        session_models(catalog(vec![])).unwrap_err(),
        AssistantError::NoProviderModels
    );
}

#[test]
fn named_session_has_no_tools_or_discovery_and_one_allowed_model() {
    let workspace = tempfile::tempdir().unwrap();
    let options = session_options(workspace.path(), MODEL, "Only cite the supplied paper.");

    assert_eq!(options.model.as_deref(), Some(MODEL));
    assert_eq!(options.policy.allowed_models.unwrap(), [MODEL]);
    assert_eq!(options.working_directory.as_deref(), Some(workspace.path()));
    assert_eq!(options.config_directory.as_deref(), Some(workspace.path()));
    assert_eq!(options.enable_config_discovery, Some(false));
    assert_eq!(options.hooks.enable_host_hooks, Some(false));
    assert_eq!(options.instructions.skip_custom_instructions, Some(true));
    assert!(options.tools.available_tools.unwrap().is_empty());
    assert!(options.mcp.servers.unwrap().is_empty());
    assert_eq!(options.events.streaming, Some(true));
}

#[test]
fn auto_uses_copilots_candidate_pool() {
    let workspace = tempfile::tempdir().unwrap();
    let options = session_options(workspace.path(), AUTO, "Only cite the supplied paper.");

    assert_eq!(options.model.as_deref(), Some(AUTO));
    assert!(options.policy.allowed_models.is_none());
    assert_eq!(options.enable_config_discovery, Some(false));
    assert!(options.tools.available_tools.unwrap().is_empty());
}

fn event(kind: &str, data: Value) -> SessionEvent {
    serde_json::from_value(json!({
        "id": "event",
        "timestamp": "2026-01-01T00:00:00Z",
        "type": kind,
        "data": data
    }))
    .unwrap()
}

fn final_event(content: &str) -> SessionEvent {
    event(
        "assistant.message",
        json!({
            "messageId": MESSAGE,
            "originatingMessageId": REQUEST,
            "model": MODEL,
            "content": content
        }),
    )
}

fn answer_text() -> String {
    json!({
        "passages": [{"text":"Synthetic finding.", "pages":[2]}],
        "evidence_limit":"One paper."
    })
    .to_string()
}

#[test]
fn deltas_are_visible_before_success_and_citations_survive_the_final_reply() {
    let mut reply = Reply::default();
    let (progress, preview) = AnswerProgress::channel();
    let content = answer_text();
    let (first, second) = content.split_at(content.len() / 2);

    for delta in [first, second] {
        let part = event(
            "assistant.message_delta",
            json!({
                "messageId": MESSAGE,
                "deltaContent": delta
            }),
        );
        assert!(
            reply
                .accept(part, REQUEST, MODEL, &progress)
                .unwrap()
                .is_none()
        );
        assert!(preview.borrow().ends_with(delta));
    }

    let pending = reply
        .accept(final_event(&content), REQUEST, MODEL, &progress)
        .unwrap();
    assert!(pending.is_none());

    let idle = event("session.idle", json!({}));
    let answer = reply
        .accept(idle, REQUEST, MODEL, &progress)
        .unwrap()
        .unwrap();
    assert_eq!(answer.passages[0].pages, [2]);
    assert_eq!(answer.passages[0].text, "Synthetic finding.");
    assert_eq!(answer.evidence_limit, "One paper.");
}

#[test]
fn malformed_mixed_or_aborted_streams_never_commit_an_answer() {
    let (progress, _) = AnswerProgress::channel();
    for invalid in [
        event("session.idle", json!({})),
        event("assistant.message_delta", json!({"messageId": MESSAGE})),
        final_event("not JSON"),
        final_event(&"x".repeat(MAX_ANSWER_BYTES + 1)),
    ] {
        let result = Reply::default().accept(invalid, REQUEST, MODEL, &progress);
        assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
    }

    let complete = final_event(&answer_text());
    for (request, model, expected) in [
        ("unrelated", MODEL, AssistantError::InvalidReply),
        (REQUEST, "unexpected", AssistantError::ProviderModel),
    ] {
        let result = Reply::default().accept(complete.clone(), request, model, &progress);
        assert_eq!(result.unwrap_err(), expected);
    }

    let mut reply = Reply::default();
    reply.accept(complete, REQUEST, MODEL, &progress).unwrap();
    let aborted = event("session.idle", json!({"aborted": true}));
    let result = reply.accept(aborted, REQUEST, MODEL, &progress);
    assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
}

#[test]
fn a_final_message_must_be_complete_and_bound_to_the_question() {
    let (progress, _) = AnswerProgress::channel();
    let mut unrelated = final_event(&answer_text());
    unrelated
        .data
        .as_object_mut()
        .unwrap()
        .remove("originatingMessageId");

    let mut partial = final_event(&answer_text());
    partial.data["chunkIndex"] = json!(0);
    partial.data["chunkCount"] = json!(2);

    for message in [unrelated, partial] {
        let result = Reply::default().accept(message, REQUEST, MODEL, &progress);
        assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
    }
}

fn finish_with_usage(usage: Value, usage_first: bool) -> Result<Answer, AssistantError> {
    finish_with_call_event("apiCallId", event("assistant.usage", usage), usage_first)
}

fn finish_with_call_event(
    identifier: &str,
    metadata: SessionEvent,
    metadata_first: bool,
) -> Result<Answer, AssistantError> {
    finish_selected_call(MODEL, identifier, metadata, metadata_first)
}

fn finish_selected_call(
    selected: &str,
    identifier: &str,
    metadata: SessionEvent,
    metadata_first: bool,
) -> Result<Answer, AssistantError> {
    let (progress, _) = AnswerProgress::channel();
    let mut reply = Reply {
        provider: Some("github"),
        ..Reply::default()
    };

    let mut message = final_event(&answer_text());
    message.data[identifier] = json!("primary");
    if selected == AUTO {
        message.data["serviceRequestId"] = json!("shared");
    }

    message.data.as_object_mut().unwrap().remove("model");

    let events = if metadata_first {
        [metadata, message]
    } else {
        [message, metadata]
    };
    for event in events {
        assert!(reply.accept(event, REQUEST, selected, &progress)?.is_none());
    }

    let idle = event("session.idle", json!({}));
    Ok(reply.accept(idle, REQUEST, selected, &progress)?.unwrap())
}

#[test]
fn auto_accepts_only_the_answering_calls_confirmed_copilot_route() {
    let usage = json!({"apiCallId": "primary", "model": MODEL, "isAuto": true});
    for first in [true, false] {
        let metadata = event("assistant.usage", usage.clone());
        assert!(finish_selected_call(AUTO, "apiCallId", metadata, first).is_ok());

        let mut background = usage.clone();
        background["apiCallId"] = json!("background");
        background["serviceRequestId"] = json!("shared");
        let conflicting = event("assistant.usage", background);
        let result = finish_selected_call(AUTO, "apiCallId", conflicting, first);
        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
    }

    for (field, value) in [
        ("apiCallId", json!("background")),
        ("isAuto", json!(false)),
        ("isAuto", Value::Null),
        ("isByok", json!(true)),
        ("model", json!("custom/model")),
    ] {
        let mut invalid = usage.clone();
        invalid[field] = value;
        let metadata = event("assistant.usage", invalid);
        let result = finish_selected_call(AUTO, "apiCallId", metadata, false);
        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
    }
}

#[test]
fn virtual_auto_resolution_waits_for_the_answering_call() {
    let (progress, _) = AnswerProgress::channel();
    let marker = event("session.auto_mode_resolved", json!({"chosenModel": AUTO}));
    let mut message = final_event(&answer_text());
    message.data["apiCallId"] = json!("primary");

    for confirmed in [false, true] {
        let mut reply = Reply::default();
        reply
            .accept(marker.clone(), REQUEST, AUTO, &progress)
            .unwrap();

        if confirmed {
            let usage = event(
                "assistant.usage",
                json!({"apiCallId": "primary", "model": MODEL, "isAuto": true}),
            );
            reply.accept(usage, REQUEST, AUTO, &progress).unwrap();
        }

        reply
            .accept(message.clone(), REQUEST, AUTO, &progress)
            .unwrap();
        let idle = event("session.idle", json!({}));
        let result = reply.accept(idle, REQUEST, AUTO, &progress);
        if confirmed {
            assert!(result.unwrap().is_some());
        } else {
            assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
        }
    }

    let mut reply = Reply::default();
    reply.accept(marker, REQUEST, AUTO, &progress).unwrap();
    let failure = event(
        "session.error",
        json!({"errorType": "quota", "message": "private"}),
    );
    let result = reply.accept(failure, REQUEST, AUTO, &progress);
    assert_eq!(result.unwrap_err(), AssistantError::ProviderQuota);
}

#[test]
fn resolved_auto_requires_matching_answer_and_usage_on_the_same_attempt() {
    let resolution = event("session.auto_mode_resolved", json!({"chosenModel": MODEL}));
    let mut message = final_event(&answer_text());
    message.data["serviceRequestId"] = json!("primary");
    let usage = event(
        "assistant.usage",
        json!({"serviceRequestId": "primary", "model": MODEL}),
    );

    let finish = |events: Vec<SessionEvent>| {
        let (progress, _) = AnswerProgress::channel();
        let mut reply = Reply {
            provider: Some("github"),
            ..Reply::default()
        };
        for item in events {
            reply.accept(item, REQUEST, AUTO, &progress)?;
        }

        reply.accept(event("session.idle", json!({})), REQUEST, AUTO, &progress)
    };

    let answer = finish(vec![resolution.clone(), message.clone(), usage.clone()]);
    assert!(answer.unwrap().is_some());

    for (field, value) in [
        ("serviceRequestId", json!("background")),
        ("model", json!("other")),
        ("responseModel", json!("other")),
        ("isAuto", json!(false)),
        ("isByok", json!(true)),
        ("modelProvider", json!("openai")),
    ] {
        let mut conflicting = usage.clone();
        conflicting.data[field] = value;
        let result = finish(vec![resolution.clone(), conflicting, message.clone()]);
        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
    }

    for change in [
        json!({"newModel": MODEL}),
        json!({"newModel": AUTO, "providerId": "other"}),
    ] {
        let switch = event("session.model_change", change);
        let result = finish(vec![
            resolution.clone(),
            switch,
            message.clone(),
            usage.clone(),
        ]);
        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
    }

    let retry = event("assistant.turn_retry", json!({"turnId": "one"}));
    let other = event(
        "session.auto_mode_resolved",
        json!({"chosenModel": "other"}),
    );
    for (first, last) in [
        (other.clone(), resolution.clone()),
        (resolution.clone(), other.clone()),
    ] {
        let marker = event("session.auto_mode_resolved", json!({"chosenModel": AUTO}));
        let conflict = finish(vec![first, marker, message.clone(), usage.clone(), last]);
        assert_eq!(conflict.unwrap_err(), AssistantError::ProviderModel);
    }

    let fresh = finish(vec![
        other,
        retry.clone(),
        resolution.clone(),
        usage.clone(),
        message.clone(),
        resolution.clone(),
    ]);
    assert!(fresh.unwrap().is_some());

    let stale = finish(vec![resolution, retry, usage, message]);
    assert_eq!(stale.unwrap_err(), AssistantError::ProviderModel);
}

#[test]
fn conflicting_background_usage_cannot_reject_a_confirmed_auto_answer() {
    for background_first in [true, false] {
        let (progress, _) = AnswerProgress::channel();
        let mut reply = Reply::default();
        let mut message = final_event(&answer_text());
        message.data["apiCallId"] = json!("primary");
        message.data["serviceRequestId"] = json!("shared");

        let confirmed = event(
            "assistant.usage",
            json!({"apiCallId": "primary", "model": MODEL, "isAuto": true}),
        );
        let background = event(
            "assistant.usage",
            json!({
                "apiCallId": "background",
                "serviceRequestId": "shared",
                "model": MODEL,
                "isAuto": false
            }),
        );

        let events = if background_first {
            [background, message, confirmed]
        } else {
            [confirmed, message, background]
        };
        for item in events {
            reply.accept(item, REQUEST, AUTO, &progress).unwrap();
        }

        let idle = event("session.idle", json!({}));
        assert!(
            reply
                .accept(idle, REQUEST, AUTO, &progress)
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn an_unidentified_failure_only_blocks_the_root_call_when_its_source_can_match() {
    for source in ["top_level", "subagent", "mcp_sampling"] {
        let failure = event(
            "model.call_failure",
            json!({"source": source, "statusCode": 429}),
        );
        let result = finish_with_call_event("apiCallId", failure, false);

        if source == "top_level" {
            assert_eq!(result.unwrap_err(), AssistantError::ProviderQuota);
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn service_and_github_ids_also_link_errors_to_the_answer() {
    for (message_id, usage_id) in [
        ("serviceRequestId", "serviceRequestId"),
        ("requestId", "providerCallId"),
    ] {
        for first in [false, true] {
            let mut usage = json!({"model": MODEL, "responseModel": "other"});
            usage[usage_id] = json!("primary");
            let route = event("assistant.usage", usage.clone());
            let result = finish_with_call_event(message_id, route, first);
            assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);

            usage["responseModel"] = json!(MODEL);
            usage["finishReason"] = json!("length");
            let truncated = event("assistant.usage", usage.clone());
            let result = finish_with_call_event(message_id, truncated, first);
            assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);

            usage[usage_id] = json!("background");
            usage["apiCallId"] = json!("primary");
            let unrelated = event("assistant.usage", usage);
            finish_with_call_event(message_id, unrelated, first).unwrap();

            let mut failure = json!({"source": "top_level", "statusCode": 429});
            failure[usage_id] = json!("primary");
            let failed = event("model.call_failure", failure);
            let result = finish_with_call_event(message_id, failed, first);
            assert_eq!(result.unwrap_err(), AssistantError::ProviderQuota);
        }
    }
}

fn dispatch_outcome(turn: &str, outcome: &str) -> SessionEvent {
    event(
        "model.call_finished",
        json!({
            "turnId": turn,
            "interactionId": "interaction",
            "dispatchDurationMs": 10,
            "editClassifierVersion": 1,
            "outcome": outcome
        }),
    )
}

#[test]
fn only_the_final_dispatch_outcome_for_the_answer_turn_decides_acceptance() {
    let (progress, _) = AnswerProgress::channel();
    for outcome in ["rejected", "cancelled", "error", "unknown"] {
        let mut reply = Reply::default();
        let mut message = final_event(&answer_text());
        message.data["turnId"] = json!("answer");
        message.data["interactionId"] = json!("interaction");

        let rejection = dispatch_outcome("answer", outcome);
        let unrelated = dispatch_outcome("background", "success");
        for event in [message, rejection, unrelated] {
            assert!(
                reply
                    .accept(event, REQUEST, MODEL, &progress)
                    .unwrap()
                    .is_none()
            );
        }

        let idle = event("session.idle", json!({}));
        let result = reply.accept(idle, REQUEST, MODEL, &progress);
        assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
    }

    let mut reply = Reply::default();
    for event in [
        event("assistant.turn_start", json!({"turnId": "answer"})),
        dispatch_outcome("answer", "error"),
        event("assistant.turn_retry", json!({"turnId": "answer"})),
        dispatch_outcome("answer", "success"),
        final_event(&answer_text()),
        dispatch_outcome("background", "rejected"),
    ] {
        assert!(
            reply
                .accept(event, REQUEST, MODEL, &progress)
                .unwrap()
                .is_none()
        );
    }

    let idle = event("session.idle", json!({}));
    let result = reply.accept(idle, REQUEST, MODEL, &progress);
    assert!(result.unwrap().is_some());
}

#[test]
fn assistant_cancellation_invalidates_a_complete_message_before_session_idle() {
    let interrupted = event("agent.interrupted", json!({}));
    let result = finish_with_call_event("apiCallId", interrupted, false);
    assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);

    let cancelled = event("assistant.idle", json!({"aborted": true}));
    let result = finish_with_call_event("apiCallId", cancelled, false);
    assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);

    let finished = event("assistant.idle", json!({"aborted": false}));
    finish_with_call_event("apiCallId", finished, false).unwrap();
}

#[test]
fn conflicting_routes_are_rejected_unless_the_usage_is_for_another_call() {
    let matching = json!({
        "apiCallId": "primary",
        "model": MODEL,
        "provider": {"kind": "copilot", "id": "github", "label": "Copilot"}
    });

    for usage_first in [true, false] {
        finish_with_usage(matching.clone(), usage_first).unwrap();

        for (field, value) in [
            ("model", json!("another-model")),
            ("responseModel", json!("another-model")),
            ("responseModel", json!(format!("{MODEL}-mini"))),
            ("responseModel", json!(format!("{MODEL}-2026-02-31"))),
            ("isByok", json!(true)),
            ("isAuto", json!(true)),
            ("byokKind", json!("remote_user")),
            ("modelProvider", json!("other")),
            (
                "provider",
                json!({"kind":"copilot", "id":"other", "label":"Other"}),
            ),
        ] {
            let mut usage = matching.clone();
            usage[field] = value;
            let result = finish_with_usage(usage.clone(), usage_first);
            assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);

            usage["apiCallId"] = Value::Null;
            let unattributed = finish_with_usage(usage.clone(), usage_first);
            assert_eq!(unattributed.unwrap_err(), AssistantError::ProviderModel);

            usage["apiCallId"] = json!("background");
            finish_with_usage(usage, usage_first).unwrap();
        }
    }
}

#[test]
fn response_identity_can_name_the_selected_model_or_its_dated_snapshot() {
    for reported in [MODEL.to_owned(), format!("{MODEL}-2026-01-15")] {
        let usage = json!({
            "apiCallId": "primary",
            "model": MODEL,
            "responseModel": reported
        });

        finish_with_usage(usage.clone(), true).unwrap();
        finish_with_usage(usage, false).unwrap();
    }
}

#[test]
fn only_root_agent_messages_can_answer_the_question() {
    let (progress, _) = AnswerProgress::channel();
    for agent in [None, Some(""), Some("child")] {
        let mut reply = Reply::default();
        let mut message = final_event(&answer_text());
        message.agent_id = agent.map(str::to_owned);

        let result = reply.accept(message, REQUEST, MODEL, &progress);
        if agent == Some("child") {
            assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
            continue;
        }

        assert!(result.unwrap().is_none());
        let idle = event("session.idle", json!({"mode": "interactive"}));
        let result = reply.accept(idle, REQUEST, MODEL, &progress);
        assert!(result.unwrap().is_some());
    }
}

#[test]
fn a_parseable_answer_still_requires_a_successful_finish() {
    for usage_first in [true, false] {
        let complete = json!({
            "apiCallId": "primary",
            "model": MODEL,
            "finishReason": "stop"
        });
        finish_with_usage(complete.clone(), usage_first).unwrap();

        for (field, value) in [
            ("finishReason", json!("length")),
            ("finishReason", json!("content_filter")),
            ("finishReason", json!("tool_calls")),
            ("contentFilterTriggered", json!(true)),
        ] {
            let mut usage = complete.clone();
            usage[field] = value;
            let result = finish_with_usage(usage.clone(), usage_first);
            assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);

            usage["apiCallId"] = Value::Null;
            let unattributed = finish_with_usage(usage.clone(), usage_first);
            assert_eq!(unattributed.unwrap_err(), AssistantError::InvalidReply);

            usage["serviceRequestId"] = json!("unknown");
            let disjoint = finish_with_usage(usage.clone(), usage_first);
            assert_eq!(disjoint.unwrap_err(), AssistantError::InvalidReply);

            usage["apiCallId"] = json!("background");
            finish_with_usage(usage, usage_first).unwrap();
        }
    }
}

#[test]
fn an_autopilot_pause_cannot_complete_an_interactive_answer() {
    let (progress, _) = AnswerProgress::channel();
    for mode in ["interactive", "autopilot", "plan"] {
        let mut reply = Reply::default();
        let message = final_event(&answer_text());
        reply.accept(message, REQUEST, MODEL, &progress).unwrap();

        let idle = event("session.idle", json!({"mode": mode}));
        let result = reply.accept(idle, REQUEST, MODEL, &progress);
        if mode == "interactive" {
            assert!(result.unwrap().is_some());
        } else {
            assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
        }
    }
}

#[test]
fn conflicting_turn_models_are_rejected_even_without_message_metadata() {
    let (progress, _) = AnswerProgress::channel();
    for kind in [
        "assistant.turn_start",
        "assistant.turn_retry",
        "assistant.turn_end",
    ] {
        let turn = event(kind, json!({"turnId": "one", "model": "other"}));
        let result = Reply::default().accept(turn, REQUEST, MODEL, &progress);

        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
    }
}

#[test]
fn conflicting_deltas_and_provider_changes_are_rejected() {
    let (progress, _) = AnswerProgress::channel();
    let mut reply = Reply::default();
    let delta = event(
        "assistant.message_delta",
        json!({"messageId": MESSAGE, "deltaContent": "different"}),
    );
    reply.accept(delta, REQUEST, MODEL, &progress).unwrap();

    let result = reply.accept(final_event(&answer_text()), REQUEST, MODEL, &progress);
    assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);

    for change in [
        json!({"newModel": MODEL, "providerId": "other"}),
        json!({"newModel": "another-model", "providerId": "github"}),
    ] {
        let mut reply = Reply {
            provider: Some("github"),
            ..Reply::default()
        };
        let change = event("session.model_change", change);
        let result = reply.accept(change, REQUEST, MODEL, &progress);
        assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
    }
}

#[test]
fn runtime_failures_preserve_actions_without_exposing_provider_text() {
    let (progress, _) = AnswerProgress::channel();
    for (code, expected) in [
        (401, AssistantError::CopilotLogin),
        (403, AssistantError::CopilotAccess),
        (402, AssistantError::ProviderQuota),
        (429, AssistantError::ProviderQuota),
        (503, AssistantError::ProviderNetwork),
        (504, AssistantError::ProviderTimeout),
    ] {
        let failure = event(
            "session.error",
            json!({
                "errorType": "provider",
                "statusCode": code,
                "message": "private synthetic paper text"
            }),
        );
        let error = Reply::default()
            .accept(failure, REQUEST, MODEL, &progress)
            .unwrap_err();

        assert_eq!(error, expected);
        assert!(!error.to_string().contains("private"));
    }
}

#[test]
fn sdk_errors_keep_transport_failures_distinct_from_account_failures() {
    let disconnected = ErrorKind::Protocol(ProtocolErrorKind::RequestCancelled);
    let timeout = ErrorKind::Session(SessionErrorKind::Timeout(ANSWER_TIMEOUT));

    for (kind, expected) in [
        (disconnected, AssistantError::ProviderNetwork),
        (timeout, AssistantError::ProviderTimeout),
        (ErrorKind::Json, AssistantError::InvalidReply),
        (ErrorKind::Rpc { code: 401 }, AssistantError::CopilotLogin),
        (ErrorKind::Rpc { code: 403 }, AssistantError::CopilotAccess),
    ] {
        let error = copilot_sdk::Error::with_message(kind, "private diagnostic");
        assert_eq!(sdk_error(error), expected);
    }
}

#[test]
fn changed_preferences_stop_dispatch_before_polling_the_sdk() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let changed = || Err(AssistantError::ProviderPreferencesChanged);
    let operation = async { panic!("an invalidated dispatch must never start") };

    let result: Result<(), _> = runtime.block_on(admitted(&changed, operation));
    assert_eq!(result, Err(AssistantError::ProviderPreferencesChanged));
}

#[test]
fn only_root_dispatches_on_the_answer_turn_can_contradict_the_selection() {
    let (progress, _) = AnswerProgress::channel();
    for (turn, model, parent, conflict) in [
        ("answer", MODEL, None, false),
        ("background", "other", None, false),
        ("answer", "other", Some("tool"), false),
        ("answer", "other", None, true),
    ] {
        let mut reply = Reply::default();
        let dispatch = event(
            "model.call_start",
            json!({
                "turnId": turn,
                "model": model,
                "parentToolCallId": parent
            }),
        );
        for part in [
            event("assistant.turn_start", json!({"turnId": "answer"})),
            dispatch,
            final_event(&answer_text()),
            dispatch_outcome("answer", "success"),
        ] {
            reply.accept(part, REQUEST, MODEL, &progress).unwrap();
        }

        let idle = event("session.idle", json!({}));
        let result = reply.accept(idle, REQUEST, MODEL, &progress);
        if conflict {
            assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
        } else {
            assert!(result.unwrap().is_some());
        }
    }
}

#[test]
fn capacity_retry_replaces_refused_output_and_rejects_late_replays() {
    let (progress, preview) = AnswerProgress::channel();
    let mut reply = Reply::default();
    let delta = event(
        "assistant.message_delta",
        json!({"messageId": "refused", "deltaContent": "discard me"}),
    );
    reply.accept(delta, REQUEST, MODEL, &progress).unwrap();
    assert_eq!(preview.borrow().as_str(), "discard me");

    let wait = event(
        "assistant.service_tier_wait",
        json!({
            "attempt": 1,
            "turnId": "answer",
            "serviceTier": "flex",
            "retryAfterSeconds": 1,
            "remainingBudgetSeconds": 10,
            "discardedMessageIds": ["refused"]
        }),
    );
    reply.accept(wait, REQUEST, MODEL, &progress).unwrap();
    assert!(preview.borrow().is_empty());
    assert_eq!(
        reply.check_message("refused".into()),
        Err(AssistantError::InvalidReply)
    );

    let content = answer_text();
    let retry = event(
        "assistant.message_delta",
        json!({"messageId": MESSAGE, "deltaContent": content}),
    );
    reply.accept(retry, REQUEST, MODEL, &progress).unwrap();
    assert_eq!(preview.borrow().as_str(), content);

    let message = final_event(&content);
    reply.accept(message, REQUEST, MODEL, &progress).unwrap();
    let idle = event("session.idle", json!({}));
    assert!(
        reply
            .accept(idle, REQUEST, MODEL, &progress)
            .unwrap()
            .is_some()
    );
}

#[test]
fn credit_cap_exhaustion_without_an_http_status_reports_quota() {
    let (progress, _) = AnswerProgress::channel();
    let failure = event(
        "session.error",
        json!({
            "errorType": "session_limits",
            "errorCode": "ai_credit_soft_cap_exhausted",
            "message": "private"
        }),
    );
    let error = Reply::default()
        .accept(failure, REQUEST, MODEL, &progress)
        .unwrap_err();

    assert_eq!(error, AssistantError::ProviderQuota);
}

#[test]
fn a_successful_retry_requires_its_own_answer() {
    for rejected in [true, false] {
        let (progress, preview) = AnswerProgress::channel();
        let mut reply = Reply::default();
        let start = event("assistant.turn_start", json!({"turnId": "answer"}));
        let content = answer_text();
        let delta = event(
            "assistant.message_delta",
            json!({"messageId": MESSAGE, "deltaContent": content}),
        );

        for part in [start, delta, final_event(&content)] {
            reply.accept(part, REQUEST, MODEL, &progress).unwrap();
        }
        assert_eq!(preview.borrow().as_str(), content);

        if rejected {
            let failure = dispatch_outcome("answer", "rejected");
            reply.accept(failure, REQUEST, MODEL, &progress).unwrap();
            assert!(preview.borrow().is_empty());
        }

        let retry = event("assistant.turn_retry", json!({"turnId": "answer"}));
        let success = dispatch_outcome("answer", "success");
        for part in [retry, success] {
            reply.accept(part, REQUEST, MODEL, &progress).unwrap();
        }
        assert!(preview.borrow().is_empty());

        let idle = event("session.idle", json!({}));
        let result = reply.accept(idle, REQUEST, MODEL, &progress);
        assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
    }
}

#[test]
fn a_replacement_message_can_complete_the_retried_turn() {
    let (progress, _) = AnswerProgress::channel();
    let mut reply = Reply::default();
    let mut replacement = final_event(&answer_text());
    replacement.data["messageId"] = json!("replacement");

    for part in [
        event("assistant.turn_start", json!({"turnId": "answer"})),
        final_event(&answer_text()),
        event(
            "assistant.usage",
            json!({"model": MODEL, "finishReason": "length"}),
        ),
        dispatch_outcome("answer", "rejected"),
        event("assistant.turn_retry", json!({"turnId": "answer"})),
        replacement,
        dispatch_outcome("answer", "success"),
    ] {
        reply.accept(part, REQUEST, MODEL, &progress).unwrap();
    }

    let idle = event("session.idle", json!({}));
    let result = reply.accept(idle, REQUEST, MODEL, &progress);
    assert!(result.unwrap().is_some());
}

#[test]
fn a_message_cannot_move_streamed_text_to_a_different_turn() {
    for turn in [None, Some("answer"), Some("other"), Some("")] {
        let (progress, _) = AnswerProgress::channel();
        let mut reply = Reply::default();
        let start = event("assistant.turn_start", json!({"turnId": "answer"}));
        let content = answer_text();
        let delta = event(
            "assistant.message_delta",
            json!({"messageId": MESSAGE, "deltaContent": content}),
        );
        reply.accept(start, REQUEST, MODEL, &progress).unwrap();
        reply.accept(delta, REQUEST, MODEL, &progress).unwrap();

        let mut message = final_event(&content);
        if let Some(id) = turn {
            message.data["turnId"] = json!(id);
        }

        let result = reply.accept(message, REQUEST, MODEL, &progress);
        if matches!(turn, None | Some("answer")) {
            assert!(result.unwrap().is_none());
            assert!(reply.answer.is_some());
        } else {
            assert_eq!(result.unwrap_err(), AssistantError::InvalidReply);
            assert!(reply.answer.is_none());
        }
    }
}

#[test]
fn device_challenges_require_the_official_page_and_a_short_lived_code() {
    let mut challenge = json!({
        "kind": "device-code",
        "userCode": "ABCD-1234",
        "verificationUri": DEVICE_PAGE,
        "interval": 5,
        "expiresIn": 60
    });
    let parse = |value: &Value| device_challenge(serde_json::from_value(value.clone()).unwrap());

    let (code, wait) = parse(&challenge).unwrap();
    assert_eq!(code.as_str(), "ABCD-1234");
    assert_eq!(wait, Duration::from_secs(60));

    challenge["expiresIn"] = json!(3600);
    assert_eq!(parse(&challenge).unwrap().1, MAX_SIGN_IN_WAIT);

    for (key, value) in [
        ("expiresIn", json!(0)),
        ("expiresIn", json!(-1)),
        (
            "verificationUri",
            json!("https://github.com.example/login/device"),
        ),
        ("userCode", json!("ABCD-1\n34")),
        ("userCode", json!("ABCD1234")),
    ] {
        let mut invalid = challenge.clone();
        invalid[key] = value;
        assert!(matches!(parse(&invalid), Err(AssistantError::CopilotLogin)));
    }
}

#[test]
fn authorization_requires_a_completed_github_inference_account() {
    let completed = json!({
        "kind": "completed",
        "account": {
            "accountId": "fixture",
            "kind": "gitHub",
            "host": "https://github.com",
            "login": "Test-Reader",
            "supportsInference": true
        }
    });
    let parse = |value: Value| authorized_account(serde_json::from_value(value).unwrap());
    assert_eq!(parse(completed.clone()).unwrap(), LOGIN);

    for (key, value) in [
        ("host", json!("other.example")),
        ("login", json!("")),
        ("supportsInference", json!(false)),
    ] {
        let mut invalid = completed.clone();
        invalid["account"][key] = value;
        assert!(parse(invalid).is_err());
    }

    assert!(parse(json!({"kind": "plaintext-consent-required"})).is_err());
}

#[test]
fn saved_account_must_match_one_github_inference_identity() {
    let account = json!({
        "accountId": "account",
        "kind": "gitHub",
        "login": "Test-Reader",
        "host": "https://github.com",
        "supportsInference": true
    });
    let resolve = |accounts| saved_account_id(serde_json::from_value(accounts).unwrap(), LOGIN);
    assert_eq!(resolve(json!([account])).unwrap(), "account");
    assert_eq!(
        resolve(json!([account, account])),
        Err(AssistantError::CopilotLogin)
    );

    for (field, value) in [
        ("accountId", json!("")),
        ("host", json!("github.com.example.org")),
        ("login", json!("different")),
        ("supportsInference", json!(false)),
    ] {
        let mut invalid = account.clone();
        invalid[field] = value;

        assert_eq!(resolve(json!([invalid])), Err(AssistantError::CopilotLogin));
    }
}

#[test]
fn saved_account_catalog_rejects_unattributed_and_malformed_models() {
    let model = json!({
        "id": MODEL,
        "name": MODEL,
        "capabilities": {},
        "provider": {"id": "github", "kind": "copilot", "label": "Copilot"}
    });
    let available = session_models(catalog(vec![model.clone()])).unwrap();
    assert_eq!(available[0].id, MODEL);

    assert!(matches!(
        session_models(catalog(vec![model.clone(), Value::Null])),
        Err(AssistantError::InvalidReply)
    ));

    let mut unattributed = model;
    unattributed["provider"] = Value::Null;
    assert!(matches!(
        session_models(catalog(vec![unattributed])),
        Err(AssistantError::NoProviderModels)
    ));
}

#[test]
fn github_cli_cannot_impersonate_a_copilot_user() {
    let mut status = auth();
    status["authType"] = json!("gh-cli");
    let status = serde_json::from_value(status).unwrap();

    assert!(requires_interactive_login(&status));
    assert_eq!(
        github_login(status, None),
        Err(AssistantError::CopilotLogin)
    );
}

#[test]
fn browser_sign_in_only_opens_the_github_authorization_page() {
    let challenge = |url: &str| {
        serde_json::from_value(json!({
            "kind": "open-url",
            "url": url,
        }))
        .unwrap()
    };

    let page = "https://github.com/login/oauth/authorize?client_id=fixture&state=test";
    assert_eq!(browser_url(challenge(page)).unwrap().as_str(), page);

    for url in [
        "http://github.com/login/oauth/authorize?client_id=test",
        "https://github.com.example.org/login/oauth/authorize?client_id=test",
        "https://github.com@evil.example/login/oauth/authorize?client_id=test",
        "https://github.com/login/device",
        "https://github.com/login/oauth/authorize?state=test\n",
        "https://github.com/login/oauth/authorize?state=test#fragment",
    ] {
        assert!(matches!(
            browser_url(challenge(url)),
            Err(AssistantError::CopilotLogin)
        ));
    }

    assert!(device_challenge(challenge(page)).is_err());
}

#[test]
fn only_signed_out_or_github_cli_sessions_start_interactive_login() {
    let mut status = auth();
    for (authenticated, source, interactive) in [
        (false, "user", true),
        (true, "user", false),
        (true, "gh-cli", true),
        (true, "token", false),
    ] {
        status["isAuthenticated"] = json!(authenticated);
        status["authType"] = json!(source);
        let parsed = serde_json::from_value(status.clone()).unwrap();
        assert_eq!(requires_interactive_login(&parsed), interactive);
    }
}

#[test]
fn cancelling_while_the_browser_launch_is_queued_skips_the_launcher() {
    let (prompt, dialog) = tokio::sync::oneshot::channel();
    drop(dialog);

    let result = open_sign_in(prompt, || panic!("cancelled sign-in opened a browser"));
    assert_eq!(result, Err(AssistantError::CopilotLogin));
}

#[test]
fn auto_checks_concrete_identities_even_without_a_resolution() {
    let (progress, _) = AnswerProgress::channel();
    let mut message = final_event(&answer_text());
    message.data["apiCallId"] = json!("primary");

    for (model, reported, valid) in [
        (AUTO, "another-model", false),
        ("another-model", MODEL, false),
        (MODEL, "another-model", false),
        (AUTO, AUTO, true),
        (MODEL, &format!("{MODEL}-2026-01-15"), true),
    ] {
        let mut reply = Reply::default();
        let usage = event(
            "assistant.usage",
            json!({
                "apiCallId": "primary",
                "model": model,
                "isAuto": true,
                "responseModel": reported
            }),
        );
        reply.accept(usage, REQUEST, AUTO, &progress).unwrap();
        reply
            .accept(message.clone(), REQUEST, AUTO, &progress)
            .unwrap();

        let idle = event("session.idle", json!({}));
        let result = reply.accept(idle, REQUEST, AUTO, &progress);
        if valid {
            assert!(result.unwrap().is_some());
        } else {
            assert_eq!(result.unwrap_err(), AssistantError::ProviderModel);
        }
    }
}

#[test]
fn websocket_recovery_requires_a_successful_dispatch_for_the_answer() {
    let (progress, _) = AnswerProgress::channel();
    for (action, turn, recovered) in [
        ("http_fallback", "answer", true),
        ("stale_reconnect", "answer", true),
        ("lost_turn_retry", "answer", true),
        ("returned", "answer", false),
        ("http_fallback", "background", false),
    ] {
        let mut reply = Reply::default();
        let failure = event(
            "model.call_failure",
            json!({"source": "top_level", "websocketAttemptDisposition": action}),
        );
        for item in [
            event("assistant.turn_start", json!({"turnId": "answer"})),
            failure,
            final_event(&answer_text()),
            dispatch_outcome(turn, "success"),
        ] {
            reply.accept(item, REQUEST, MODEL, &progress).unwrap();
        }

        let idle = event("session.idle", json!({}));
        let result = reply.accept(idle, REQUEST, MODEL, &progress);
        if recovered {
            assert!(result.unwrap().is_some());
        } else {
            assert_eq!(result.unwrap_err(), AssistantError::CopilotAccess);
        }
    }
}
