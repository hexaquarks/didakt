use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::paper::PaperId;

use super::{
    Answer, AnswerFuture, AnswerProgress, Assistant, AssistantError, AssistantPrompt,
    AssistantTransport, PaperEvidence, Passage, Provider, ReplyUpdate,
};

const FIXTURE_TIMEOUT: Duration = Duration::from_secs(3);

struct Request {
    input: Value,
    instructions: String,
    reply: oneshot::Sender<Result<Answer, AssistantError>>,
    progress: Option<AnswerProgress>,
}

struct FakeTransport(mpsc::Sender<Request>);

impl AssistantTransport for FakeTransport {
    fn answer<'a>(&'a self, prompt: &'a AssistantPrompt) -> AnswerFuture<'a> {
        self.answer_request(prompt, None)
    }

    fn answer_streaming<'a>(
        &'a self,
        prompt: &'a AssistantPrompt,
        progress: AnswerProgress,
    ) -> AnswerFuture<'a> {
        self.answer_request(prompt, Some(progress))
    }
}

impl FakeTransport {
    fn answer_request<'a>(
        &'a self,
        prompt: &'a AssistantPrompt,
        progress: Option<AnswerProgress>,
    ) -> AnswerFuture<'a> {
        Box::pin(async move {
            let (reply, response) = oneshot::channel();
            let request = Request {
                input: serde_json::from_str(&prompt.input).unwrap(),
                instructions: prompt.instructions.clone(),
                reply,
                progress,
            };
            self.0.send(request).unwrap();

            response.await.unwrap()
        })
    }
}

#[test]
fn pasted_question_preserves_whitespace_and_normalizes_terminal_line_breaks() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["A telescope detected photons.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));

    assistant.paste_into_draft("  α\r\n\tβ\rγ\u{7}\n");
    let expected = "  α\n\tβ\nγ\n";
    let conversation = assistant.conversation().unwrap();
    assert_eq!(conversation.draft, expected);
    assert_eq!(conversation.caret, expected.len());

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], expected);
}

#[test]
fn ctrl_j_inserts_a_line_between_a_literal_label_and_a_colored_paste() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["Measurements".to_owned()];
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));

    let literal = "[Pasted Content 1383 chars]";
    let paste = "λ".repeat(1383);
    assistant.paste_into_draft(literal);
    assistant.paste_into_draft(&paste);
    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('j'),
        KeyModifiers::CONTROL,
    );
    assert_eq!(
        assistant.conversation().unwrap().draft,
        format!("{literal}\n{literal}")
    );

    for width in [22, 60] {
        let mut terminal = Terminal::new(TestBackend::new(width, 18)).unwrap();
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();

        let cells = terminal.backend().buffer().content();
        let colored: String = cells
            .iter()
            .filter(|cell| cell.fg == crate::theme::LAVENDER)
            .inspect(|cell| assert_eq!(cell.bg, crate::theme::ELEVATED))
            .map(|cell| cell.symbol())
            .collect();
        assert_eq!(colored, literal);
    }

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], format!("{literal}\n{paste}"));
}

#[test]
fn scrolling_the_draft_leaves_the_caret_in_place_until_editing_resumes() {
    use crossterm::event::{MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, _requests) = fake_assistant();
    let id = version(1);
    let pages = ["Measurements".to_owned()];
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));

    let text = format!("start\n{}end", "detail\n".repeat(30));
    assistant.paste_into_draft(&text);
    let mut terminal = Terminal::new(TestBackend::new(52, 17)).unwrap();
    let mut draw = |assistant: &Assistant| {
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();
        terminal.backend().to_string()
    };

    let bottom = draw(&assistant);
    assert!(bottom.contains("end"));
    assert!(bottom.contains('▐'));

    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 12,
        row: 8,
        modifiers: KeyModifiers::NONE,
    };
    assert!(!assistant.handle_chat_scroll(MouseEvent { row: 0, ..wheel }));
    for _ in 0..30 {
        assert!(assistant.handle_chat_scroll(wheel));
    }

    let top = draw(&assistant);
    assert!(top.contains("start"));
    assert!(!top.contains("end"));
    assert_eq!(assistant.conversation().unwrap().caret, text.len());

    key(
        &mut assistant,
        paper,
        KeyCode::Char('!'),
        KeyModifiers::NONE,
    );
    assert!(draw(&assistant).contains("end!"));

    key(
        &mut assistant,
        paper,
        KeyCode::Char('c'),
        KeyModifiers::CONTROL,
    );
    assert!(!draw(&assistant).contains('▐'));
    assert!(!assistant.handle_chat_scroll(wheel));
}

#[test]
fn long_draft_expands_only_surviving_pastes_and_keeps_literal_markers() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["A telescope detected photons.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));

    let inline = "🌞".repeat(1_000);
    assistant.paste_into_draft(&inline);
    assert_eq!(assistant.conversation().unwrap().draft, inline);

    let marker = "[Pasted Content 1001 chars]";
    let first = format!("{}\n", "e\u{301}".repeat(500));
    let second = format!("{}β", "界\n".repeat(500));
    assistant.paste_into_draft(&first);
    assistant.paste_into_draft(&second);
    assert_eq!(
        assistant.conversation().unwrap().draft,
        format!("{inline}{marker}{marker} #2")
    );

    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    key(
        &mut assistant,
        paper,
        KeyCode::Backspace,
        KeyModifiers::NONE,
    );
    for character in marker.chars() {
        key(
            &mut assistant,
            paper,
            KeyCode::Char(character),
            KeyModifiers::NONE,
        );
    }
    assistant.paste_into_draft(&first);
    key(&mut assistant, paper, KeyCode::Right, KeyModifiers::NONE);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('?'),
        KeyModifiers::NONE,
    );

    let expected = format!("{inline}{marker}{first}{second}?");
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], expected);

    key(&mut assistant, paper, KeyCode::Esc, KeyModifiers::NONE);
    assistant.select_paper(Some(&version(2)));
    assert!(assistant.conversation().unwrap().draft.is_empty());
    assistant.select_paper(Some(&id));

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let retried = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(retried.input["question"], expected);

    key(&mut assistant, paper, KeyCode::Esc, KeyModifiers::NONE);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('c'),
        KeyModifiers::CONTROL,
    );
    assistant.paste_into_draft(marker);
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let literal = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(literal.input["question"], marker);
}

#[test]
fn long_typed_text_and_combining_marks_are_separate_from_atomic_pastes() {
    let (mut assistant, _) = fake_assistant();
    let id = version(1);
    let pages = ["Evidence".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let typed = "界".repeat(1_001);

    for character in typed.chars() {
        key(
            &mut assistant,
            paper,
            KeyCode::Char(character),
            KeyModifiers::NONE,
        );
    }
    assert_eq!(assistant.conversation().unwrap().draft, typed);

    assistant.paste_into_draft(&typed);
    assistant.paste_into_draft("\u{301}");
    key(
        &mut assistant,
        paper,
        KeyCode::Backspace,
        KeyModifiers::NONE,
    );
    assert!(
        assistant
            .conversation()
            .unwrap()
            .draft
            .ends_with("[Pasted Content 1001 chars]")
    );

    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    key(&mut assistant, paper, KeyCode::Delete, KeyModifiers::NONE);
    assert_eq!(assistant.conversation().unwrap().draft, typed);
}

#[test]
fn long_draft_over_budget_can_be_edited_and_sent_again() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["Evidence".to_owned()];
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));

    assistant.paste_into_draft("Keep this");
    assistant.paste_into_draft(&"界".repeat(30_000));
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!assistant.is_pending());
    assert!(requests.try_recv().is_err());
    assert!(
        assistant
            .notice()
            .unwrap()
            .to_string()
            .contains("context limit")
    );

    key(
        &mut assistant,
        paper,
        KeyCode::Backspace,
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], "Keep this");
}

#[test]
fn a_pending_delta_renders_before_completion_and_disappears_on_switch() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let first = version(1);
    let second = version(2);
    let pages = ["A telescope detected photons.".to_owned()];
    let mut terminal = Terminal::new(TestBackend::new(68, 24)).unwrap();
    let mut updates = Vec::new();

    let paper = evidence(&first, &pages, 1);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('?'),
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let held = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    let later = Instant::now() + Duration::from_secs(26);
    assert!(assistant.advance_progress(later));
    let seconds = assistant.pending_reply().unwrap().reply.elapsed_seconds();
    assert!(seconds >= 26);

    let progress = held.progress.unwrap();
    progress
        .push(r#"{"passages":[{"text":"A telescope saw 10 photons"#)
        .unwrap();

    assert!(assistant.poll_with_reply_updates(|update| updates.push(update)));
    assert_eq!(
        updates,
        [ReplyUpdate::Partial {
            paper_id: first.clone(),
            markdown: "A telescope saw 10 photons".into(),
        }]
    );
    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();
    let screen = terminal.backend().to_string();
    assert!(screen.contains("A telescope saw 10 photons"), "{screen}");
    assert!(
        screen.contains(&format!("Writing {seconds}s  1 excerpt")),
        "{screen}"
    );
    assert!(!screen.contains("Esc"), "{screen}");
    assert!(!screen.contains("Waiting"), "{screen}");
    assert!(assistant.turns().is_empty());

    assert!(!assistant.advance_progress(later));
    assert!(assistant.advance_progress(later + Duration::from_secs(1)));

    terminal
        .draw(|frame| {
            assistant.draw(
                frame,
                frame.area(),
                Some(1),
                false,
                Color::Blue,
                Color::Gray,
            );
        })
        .unwrap();
    let unfocused = terminal.backend().to_string();
    assert!(
        unfocused.contains(&format!("Writing {}s", seconds + 1)),
        "{unfocused}"
    );
    assert!(!unfocused.contains("Esc"), "{unfocused}");

    updates.clear();
    assistant.select_paper(Some(&second));
    progress.push(" and this stale text").unwrap();
    let _ = held.reply.send(Ok(supported("Stale completion.", 1)));

    assert!(assistant.poll_with_reply_updates(|update| updates.push(update)));
    assert_eq!(updates, [ReplyUpdate::Cancelled { paper_id: first }]);
    assert_eq!(assistant.pending_answer(), None);
    assert!(assistant.turns().is_empty());
}

#[test]
fn long_questions_follow_the_tail_of_streaming_and_completed_answers() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    for (width, height) in [(56, 15), (46, 28)] {
        let (mut assistant, requests) = fake_assistant();
        let id = version(1);
        let pages = ["A telescope detected photons.".to_owned()];
        let paper = evidence(&id, &pages, 1);
        assistant.select_paper(Some(&id));

        let question = format!(
            "{}What did they detect?",
            "Observation Δ café 水\n".repeat(70)
        );
        assistant.paste_into_draft(&question);
        key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
        let held = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut draw = |assistant: &Assistant| {
            terminal
                .draw(|frame| {
                    assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
                })
                .unwrap();

            let buffer = terminal.backend().buffer();
            let inner = crate::theme::paper_side_content(*buffer.area());
            let composer_top = (inner.top()..inner.bottom())
                .find(|&y| buffer[(inner.x, y)].bg == crate::theme::ELEVATED)
                .unwrap();
            for x in inner.left()..inner.right() {
                let cell = &buffer[(x, composer_top - 1)];
                assert_eq!(cell.symbol(), " ");
                assert_eq!(cell.bg, crate::theme::BACKGROUND);
            }

            terminal.backend().to_string()
        };
        assert!(draw(&assistant).contains("Waiting"));

        let answer = format!("{}Ten photons.", "Detail.\n\n".repeat(30));
        let raw = serde_json::json!({
            "passages": [{"text": &answer, "pages": [1]}],
            "evidence_limit": ""
        });
        held.progress.unwrap().push(&raw.to_string()).unwrap();
        assert!(assistant.poll());
        let streaming = draw(&assistant);

        held.reply.send(Ok(supported(&answer, 1))).unwrap();
        finish(&mut assistant);
        let complete = draw(&assistant);

        for screen in [complete, streaming] {
            assert!(screen.contains("Ten photons."), "{screen}");
            assert!(!screen.contains("What did they detect?"), "{screen}");
        }
    }
}

#[test]
fn finalizing_a_stream_preserves_the_readers_scroll_position() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["A telescope detected photons.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let mut terminal = Terminal::new(TestBackend::new(68, 20)).unwrap();
    key(
        &mut assistant,
        paper,
        KeyCode::Char('?'),
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let held = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    let answer = "The telescope detected photons.\n\n".repeat(24);
    let raw =
        serde_json::json!({"passages": [{"text": &answer, "pages": [1]}], "evidence_limit": ""});
    held.progress.unwrap().push(&raw.to_string()).unwrap();
    assert!(assistant.poll());

    let mut draw = |assistant: &Assistant| {
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();
    };
    draw(&assistant);

    let bottom = assistant.conversation().unwrap().transcript.borrow().bottom;
    for _ in 0..3 {
        key(&mut assistant, paper, KeyCode::Up, KeyModifiers::NONE);
    }
    let offset = assistant.conversation().unwrap().transcript.borrow().offset;
    assert_eq!(offset, bottom - 3);

    held.reply.send(Ok(supported(&answer, 1))).unwrap();
    finish(&mut assistant);
    draw(&assistant);

    let transcript = assistant.conversation().unwrap().transcript.borrow();
    assert_eq!(transcript.offset, offset);
    assert!(!transcript.has_new_activity());
    drop(transcript);

    key(
        &mut assistant,
        paper,
        KeyCode::Char('a'),
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Esc, KeyModifiers::NONE);
    draw(&assistant);

    let chat = assistant.conversation().unwrap();
    assert_eq!(chat.draft, "a");
    assert!(!chat.transcript.borrow().paused());
}

#[test]
fn lifecycle_reports_only_validated_turns_and_identifies_the_dispatch_provider() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let mut updates = Vec::new();

    key(
        &mut assistant,
        paper,
        KeyCode::Char('q'),
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    requests
        .recv_timeout(FIXTURE_TIMEOUT)
        .unwrap()
        .reply
        .send(Ok(supported("Fabricated reference.", 2)))
        .unwrap();

    finish_with_updates(&mut assistant, &mut updates);
    assert_eq!(
        updates.pop(),
        Some(ReplyUpdate::Failed {
            paper_id: id.clone(),
            error: AssistantError::InvalidReply,
        })
    );
    assert!(updates.is_empty());
    assert!(assistant.turns().is_empty());

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    requests
        .recv_timeout(FIXTURE_TIMEOUT)
        .unwrap()
        .reply
        .send(Ok(supported("**The threshold**", 1)))
        .unwrap();

    finish_with_updates(&mut assistant, &mut updates);
    let [
        ReplyUpdate::Finalized {
            paper_id,
            provider,
            turn,
        },
    ] = updates.as_slice()
    else {
        panic!("expected one validated turn, got {updates:?}");
    };
    assert_eq!(paper_id, &id);
    assert_eq!(*provider, Provider::Codex);
    assert_eq!(turn.question, "q");
    assert_eq!(turn.answer, "**The threshold**\n[PDF p. 1]");
    assert_eq!(turn.cited_pages, [1]);
    assert_eq!(assistant.turns(), std::slice::from_ref(turn));
}

#[test]
fn a_switch_reports_cancellation_for_the_paper_that_owned_the_request() {
    let (mut assistant, requests) = fake_assistant();
    let old_id = version(1);
    let new_id = version(2);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&old_id, &pages, 1);

    key(
        &mut assistant,
        paper,
        KeyCode::Char('q'),
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let held = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    assistant.select_paper(Some(&new_id));
    let _ = held.reply.send(Ok(supported("Stale text.", 1)));
    let mut updates = Vec::new();
    assistant.poll_with_reply_updates(|update| updates.push(update));

    assert_eq!(updates, [ReplyUpdate::Cancelled { paper_id: old_id }]);
    assert!(assistant.turns().is_empty());
    assert!(!assistant.is_pending());
}

fn finish_with_updates(assistant: &mut Assistant, updates: &mut Vec<ReplyUpdate>) {
    let started = Instant::now();
    while assistant.is_pending() {
        assert!(started.elapsed() < FIXTURE_TIMEOUT);
        assistant.poll_with_reply_updates(|update| updates.push(update));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn question_keys_send_the_typed_draft_and_same_version_history() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = [
        "A telescope saw ten photons.".to_owned(),
        "The calibration removed noise.".to_owned(),
    ];
    let paper = evidence(&id, &pages, 1);

    key(
        &mut assistant,
        paper,
        KeyCode::Char('q'),
        KeyModifiers::NONE,
    );
    key(
        &mut assistant,
        paper,
        KeyCode::Char('λ'),
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    assert_eq!(request.input["question"], "qλ");
    assert_eq!(request.input["earlier_dialogue"], serde_json::json!([]));

    request
        .reply
        .send(Ok(supported("Ten photons.", 1)))
        .unwrap();
    finish(&mut assistant);

    let paper = evidence(&id, &pages, 2);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('y'),
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    assert_eq!(request.input["question"], "y");
    assert_eq!(request.input["current_pdf_page"], 2);
    assert_eq!(
        request.input["earlier_dialogue"][0]["answer"],
        "Ten photons.\n[PDF p. 1]"
    );
}

#[test]
fn explain_requires_an_explicit_key_and_uses_the_selected_skill() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);

    key(&mut assistant, paper, KeyCode::Right, KeyModifiers::NONE);
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    assert!(requests.try_recv().is_err());

    assistant.explain(super::ChatPaper::Ready(paper));
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    assert_eq!(request.input["task"], "explain_current_page");
    assert!(request.instructions.contains("design choices"));
}

#[test]
fn switching_versions_drops_pending_replies_and_preserves_completed_turns() {
    let (mut assistant, requests) = fake_assistant();
    let old_id = version(1);
    let new_id = version(2);
    let old_pages = ["The first version saw ten photons.".to_owned()];
    let new_pages = ["The revised version saw twelve photons.".to_owned()];
    let old = evidence(&old_id, &old_pages, 1);
    let new = evidence(&new_id, &new_pages, 1);

    assistant.explain(super::ChatPaper::Ready(old));
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    request
        .reply
        .send(Ok(supported("Ten photons.", 1)))
        .unwrap();
    finish(&mut assistant);

    assistant.explain(super::ChatPaper::Ready(old));
    let stale = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    stale.reply.send(Ok(supported("Stale reply.", 1))).unwrap();

    assistant.select_paper(Some(&new_id));
    assistant.explain(super::ChatPaper::Ready(new));
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    assert_eq!(request.input["paper_version"], "2611.01234v2");
    assert_eq!(request.input["earlier_dialogue"], serde_json::json!([]));

    request
        .reply
        .send(Ok(supported("Twelve photons.", 1)))
        .unwrap();
    finish(&mut assistant);
    assert_eq!(assistant.turns()[0].answer, "Twelve photons.\n[PDF p. 1]");

    assistant.select_paper(Some(&old_id));
    assert_eq!(assistant.turns().len(), 1);
    assert_eq!(assistant.turns()[0].answer, "Ten photons.\n[PDF p. 1]");
}

#[test]
fn escape_discards_the_pending_reply_without_discarding_the_draft() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);

    submit_character(&mut assistant, paper, 'x');
    let first = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    first
        .reply
        .send(Ok(supported("Cancelled reply.", 1)))
        .unwrap();
    key(&mut assistant, paper, KeyCode::Esc, KeyModifiers::NONE);
    assistant.poll();

    assert!(!assistant.is_pending());
    assert!(assistant.turns().is_empty());

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let retry = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    assert_eq!(retry.input["question"], "x");
}

#[test]
fn missing_provider_is_recoverable_with_the_same_draft() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);

    submit_character(&mut assistant, paper, 'x');
    let failed = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    failed
        .reply
        .send(Err(AssistantError::LoginRequired))
        .unwrap();
    finish(&mut assistant);

    assert_eq!(
        assistant.notice().unwrap().to_string(),
        "Sign in with ChatGPT using codex login, then retry."
    );
    assert!(assistant.turns().is_empty());

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let retry = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    retry.reply.send(Ok(supported("Recovered.", 1))).unwrap();
    finish(&mut assistant);

    assert_eq!(assistant.turns()[0].question, "x");
    assert!(assistant.notice().is_none());
}

#[test]
fn empty_pdf_text_shows_an_evidence_limit_without_calling_the_provider() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = [String::new()];
    let paper = evidence(&id, &pages, 1);

    assistant.explain(super::ChatPaper::Ready(paper));

    assert!(!assistant.is_pending());
    assert!(
        assistant
            .notice()
            .unwrap()
            .to_string()
            .contains("no extractable text")
    );
    assert!(requests.try_recv().is_err());
}

fn fake_assistant() -> (Assistant, mpsc::Receiver<Request>) {
    let (sender, receiver) = mpsc::channel();

    (Assistant::new(FakeTransport(sender)), receiver)
}

fn version(version: u32) -> PaperId {
    PaperId::new("2611.01234", version.try_into().unwrap())
}

fn evidence<'a>(id: &'a PaperId, pages: &'a [String], current_page: usize) -> PaperEvidence<'a> {
    PaperEvidence {
        id,
        title: "Synthetic observations",
        current_page,
        pages,
    }
}

fn key(
    assistant: &mut Assistant,
    paper: PaperEvidence<'_>,
    code: KeyCode,
    modifiers: KeyModifiers,
) {
    assert!(assistant.handle_key(KeyEvent::new(code, modifiers), Some(paper)));
}

fn submit_character(assistant: &mut Assistant, paper: PaperEvidence<'_>, character: char) {
    key(
        assistant,
        paper,
        KeyCode::Char(character),
        KeyModifiers::NONE,
    );
    key(assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
}

fn supported(text: &str, page: usize) -> Answer {
    Answer {
        passages: vec![Passage {
            text: text.to_owned(),
            pages: vec![page],
        }],
        evidence_limit: String::new(),
    }
}

fn finish(assistant: &mut Assistant) {
    let deadline = Instant::now() + FIXTURE_TIMEOUT;

    while assistant.is_pending() && Instant::now() < deadline {
        assistant.poll();
        thread::sleep(Duration::from_millis(2));
    }

    assert!(!assistant.is_pending(), "assistant reply did not complete");
}

#[test]
fn compact_pane_shows_the_question_draft_and_physical_page_citation() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let mut terminal = Terminal::new(TestBackend::new(22, 12)).unwrap();

    assistant.explain(super::ChatPaper::Ready(paper));
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    request
        .reply
        .send(Ok(supported("**Ten photons.**", 1)))
        .unwrap();
    finish(&mut assistant);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('q'),
        KeyModifiers::NONE,
    );

    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let screen = terminal.backend().to_string();
    assert!(screen.contains("Intermediate"));
    assert!(screen.contains("[p. 1]"));
    assert!(screen.contains("• Ten photons."));
    assert!(!screen.contains("**Ten photons.**"));
    assert!(screen.contains("› q"));
    assert!(screen.contains("GPT-6.3 Astra"));

    let caret = terminal.get_cursor_position().unwrap();
    assert_eq!(
        terminal.backend().buffer()[(caret.x - 1, caret.y)].symbol(),
        "q"
    );
}

#[test]
fn transcript_starts_one_empty_row_below_the_switcher() {
    use crossterm::event::{MouseButton, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend, layout::Position, style::Color};

    use super::{CitationKey, SelectionAction};
    use crate::{conversation_storage::CompletedTurn, theme};

    let first_reply = "Reply row 1 wraps cleanly here";
    let rest = (2..=24)
        .map(|line| format!("Reply row {line}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let answer = format!("{first_reply}\n\n[PDF p. 1]\n\n{rest}");

    for (width, height, separator, shaded_padding) in [(22, 12, 1, false), (68, 24, 3, true)] {
        let (mut assistant, _) = fake_assistant();
        let id = version(1);
        assistant.restore_chat(
            &id,
            vec![CompletedTurn {
                question: "testing".to_owned(),
                answer: answer.clone(),
                cited_pages: vec![1],
            }],
        );
        assistant.select_paper(Some(&id));

        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut hover = theme::Hover::default();
        let draw = |terminal: &mut Terminal<TestBackend>,
                    assistant: &Assistant,
                    hover: &mut theme::Hover| {
            hover.begin_frame(false);
            terminal
                .draw(|frame| {
                    assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
                    assistant.hover_citations(frame, hover);
                })
                .unwrap();
        };

        let check_first_row = |terminal: &Terminal<TestBackend>, expected: &str, padded: bool| {
            let buffer = terminal.backend().buffer();
            let inner = theme::paper_side_content(*buffer.area());
            let gap = inner.top() + 1;
            let first = gap + 1;
            for x in inner.left()..inner.right() {
                let cell = &buffer[(x, gap)];
                assert_eq!(cell.symbol(), " ");
                assert_eq!(cell.bg, theme::BACKGROUND);

                if padded {
                    let cell = &buffer[(x, first)];
                    assert_eq!(cell.symbol(), " ");
                    assert_eq!(cell.bg, theme::ELEVATED);
                }
            }

            let text_row = first + u16::from(padded);
            let first_message: String = (inner.left()..inner.right())
                .map(|x| buffer[(x, text_row)].symbol())
                .collect();
            assert!(
                first_message.contains(expected),
                "{width}x{height}: {first_message}"
            );
        };

        draw(&mut terminal, &assistant, &mut hover);
        check_first_row(&terminal, "testing", shaded_padding);

        assistant.set_chat_scroll(separator);
        draw(&mut terminal, &assistant, &mut hover);
        check_first_row(&terminal, "Reply row 1", false);
        assert_eq!(
            assistant.conversation().unwrap().transcript.borrow().offset,
            separator
        );

        let buffer = terminal.backend().buffer();
        let inner = theme::paper_side_content(*buffer.area());
        let find_text = |needle: &str| {
            (inner.top()..inner.bottom())
                .find_map(|y| {
                    let row: String = (inner.left()..inner.right())
                        .map(|x| buffer[(x, y)].symbol())
                        .collect();
                    let byte = row.find(needle)?;
                    let column = row[..byte].chars().count() as u16;
                    Some(Position::new(inner.left() + column, y))
                })
                .unwrap_or_else(|| panic!("{width}x{height}: missing {needle:?}"))
        };
        let citation = find_text("[p. 1]");
        let start = find_text("Reply");
        let mut end = find_text("here");
        end.x += 3;
        if !shaded_padding {
            assert_eq!(end.y, start.y + 1);
        }

        let stale_citation = Position::new(citation.x, citation.y + 1);
        assert!(!hover.move_to(Some(stale_citation)));
        assert!(hover.move_to(Some(citation)));
        hover.clear();

        assistant.press_citation(stale_citation);
        assert_eq!(assistant.release_citation(stale_citation), None);
        assistant.press_citation(citation);
        assert_eq!(assistant.release_citation(citation).unwrap().get(), 1);

        assistant.begin_chat_click(start);
        assistant.press_chat_text(start);
        assert_eq!(
            assistant.drag_chat_text(MouseEventKind::Drag(MouseButton::Left), end, true),
            SelectionAction::Handled
        );
        assert_eq!(
            assistant.drag_chat_text(MouseEventKind::Up(MouseButton::Left), end, true),
            SelectionAction::Copy(first_reply.to_owned())
        );
        assistant.clear_chat_selection();

        assistant.move_citation_focus(true);
        draw(&mut terminal, &assistant, &mut hover);
        assert_eq!(
            Some(terminal.backend().buffer()[citation].bg),
            theme::selected_control(theme::ACCENT).bg
        );
        assert!(matches!(
            assistant.citation_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            CitationKey::Open(page) if page.get() == 1
        ));
    }
}

#[test]
fn transcript_leaves_one_unshaded_row_above_the_composer() {
    use ratatui::{Terminal, backend::TestBackend, layout::Position, style::Color};

    for (width, height, composer_padding) in [(22, 12, 0), (68, 24, 1)] {
        let (mut assistant, requests) = fake_assistant();
        let id = version(1);
        let pages = ["The paper sets a photon threshold.".to_owned()];
        let paper = evidence(&id, &pages, 1);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();

        key(&mut assistant, paper, KeyCode::Right, KeyModifiers::NONE);
        for character in "Draft".chars() {
            key(
                &mut assistant,
                paper,
                KeyCode::Char(character),
                KeyModifiers::NONE,
            );
        }
        assistant.explain(super::ChatPaper::Ready(paper));
        let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
        let reply = (1..=24)
            .map(|line| format!("Reply row {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        request.reply.send(Ok(supported(&reply, 1))).unwrap();
        finish(&mut assistant);

        let draw = |terminal: &mut Terminal<TestBackend>, assistant: &Assistant| {
            terminal
                .draw(|frame| {
                    assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
                })
                .unwrap();
            terminal.backend().to_string()
        };
        let screen = draw(&mut terminal, &assistant);
        let caret = terminal.get_cursor_position().unwrap();
        let gap_row = caret.y - composer_padding - 1;
        let last_transcript_row = usize::from(gap_row - 1);
        let last_visible_line = screen.lines().nth(last_transcript_row).unwrap();

        let buffer = terminal.backend().buffer();
        let inner = crate::theme::paper_side_content(*buffer.area());
        for x in inner.left()..inner.right() {
            let cell = &buffer[(x, gap_row)];
            assert_eq!(cell.symbol(), " ", "{width}x{height}: {screen}");
            assert_eq!(cell.bg, crate::theme::BACKGROUND);
        }
        assert_eq!(buffer[(inner.x, gap_row + 1)].bg, crate::theme::ELEVATED);

        assert!(!screen.contains("Advanced"), "{screen}");
        assert!(screen.contains("› Draft"), "{screen}");
        assert!(screen.contains("GPT-6.3 Astra"), "{screen}");
        for hint in ["prefix+", "Level:", "Ctrl-x e", "Enter", "Ask", "Read"] {
            assert!(!screen.contains(hint), "{width}x{height}: {screen}");
        }
        assert!(
            last_visible_line.contains("[p. 1]"),
            "{width}x{height}: {last_visible_line}"
        );

        key(&mut assistant, paper, KeyCode::Up, KeyModifiers::NONE);
        let scrolled = draw(&mut terminal, &assistant);
        assert_ne!(
            scrolled.lines().nth(last_transcript_row),
            Some(last_visible_line)
        );
        assert!(scrolled.contains("↓ Back to bottom"));
        assert!(!scrolled.contains("New activity"));

        key(&mut assistant, paper, KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(draw(&mut terminal, &assistant), screen);

        let buffer = terminal.backend().buffer();
        let citation_row = gap_row - 1;
        let citation_column = (inner.left()..inner.right())
            .find(|&x| buffer[(x, citation_row)].symbol() == "[")
            .unwrap();
        let citation = Position::new(citation_column, citation_row);
        let gap = Position::new(citation_column, gap_row);
        assistant.press_citation(gap);
        assert_eq!(assistant.release_citation(gap), None);
        assistant.press_citation(citation);
        assert_eq!(
            assistant.release_citation(citation).map(|page| page.get()),
            Some(1)
        );
    }
}

#[test]
fn sent_questions_and_the_composer_share_an_aligned_accent_chevron() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["A telescope detected photons.".to_owned()];
    let paper = evidence(&id, &pages, 1);

    key(
        &mut assistant,
        paper,
        KeyCode::Char('Q'),
        KeyModifiers::SHIFT,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    request
        .reply
        .send(Ok(supported("Ten photons.", 1)))
        .unwrap();
    finish(&mut assistant);
    assistant.paste_into_draft("Draft");

    for (width, height) in [(22, 12), (68, 24)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let markers: Vec<_> = buffer
            .content
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.symbol() == "›")
            .collect();
        assert_eq!(markers.len(), 2);

        let columns = usize::from(width);
        assert_eq!(markers[0].0 % columns, markers[1].0 % columns);
        for ((index, cell), initial) in markers.into_iter().zip(["Q", "D"]) {
            assert_eq!(cell.fg, crate::theme::FOCUS);
            assert_eq!(buffer.content[index + 1].symbol(), " ");
            assert_eq!(buffer.content[index + 2].symbol(), initial);
        }
    }
}

#[test]
fn long_draft_moves_by_wrapped_rows_and_keeps_its_column_across_short_lines() {
    let (mut assistant, _) = fake_assistant();
    let id = version(1);
    let pages = ["A telescope detected photons.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));
    assistant.paste_into_draft("abcdefghi\nx\n123");

    let width = &assistant.conversation().unwrap().draft_width;
    width.set(5);
    for expected in ["abcdefghi\nx", "abcdefgh", "abc"] {
        key(&mut assistant, paper, KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(assistant.conversation().unwrap().caret, expected.len());
    }

    assistant.conversation().unwrap().draft_width.set(9);
    key(&mut assistant, paper, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        assistant.conversation().unwrap().caret,
        "abcdefghi\nx".len()
    );
}

#[test]
fn prompt_padding_and_trailing_cells_use_texos_prompt_background() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let mut terminal = Terminal::new(TestBackend::new(68, 24)).unwrap();

    submit_character(&mut assistant, paper, 'q');
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    request
        .reply
        .send(Ok(supported("Ten photons.", 1)))
        .unwrap();
    finish(&mut assistant);

    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let prompt_cell = buffer
        .content
        .iter()
        .position(|cell| cell.symbol() == "›")
        .unwrap();
    let prompt_row = prompt_cell / usize::from(buffer.area.width);
    let final_column = buffer.area.right() - crate::theme::PANEL_PADDING - 1;
    for row in [prompt_row - 1, prompt_row, prompt_row + 1] {
        assert_eq!(
            buffer[(final_column, row as u16)].bg,
            crate::theme::ELEVATED
        );
    }

    let screen = terminal.backend().to_string();
    let input_row = screen
        .lines()
        .position(|line| line.contains("Type a question"))
        .unwrap();
    let padding_row = input_row + 1;
    let status_row = padding_row + 1;
    let status = screen.lines().nth(status_row).unwrap();

    assert!(status.contains("GPT-6.3 Astra"), "{status}");
    assert_eq!(
        buffer[(final_column, padding_row as u16)].bg,
        crate::theme::ELEVATED
    );
    assert_eq!(
        buffer[(final_column, status_row as u16)].bg,
        crate::theme::BACKGROUND
    );
}

#[test]
fn markdown_rendering_cannot_turn_model_text_into_a_physical_citation() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let mut terminal = Terminal::new(TestBackend::new(68, 24)).unwrap();

    assistant.explain(super::ChatPaper::Ready(paper));
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    let encoded_claim = "A claim &#91;**PDF** p. 99&#93;.";
    request.reply.send(Ok(supported(encoded_claim, 1))).unwrap();
    finish(&mut assistant);

    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let screen = terminal.backend().to_string();
    assert!(screen.contains(encoded_claim));
    assert!(screen.contains("[p. 1]"));
    assert!(!screen.contains("[PDF p. 99]"));
    assert!(!screen.contains("[p. 99]"));
}

#[test]
fn the_chat_edits_graphemes_in_place() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);

    for character in "hotonss\u{0301}".chars() {
        key(
            &mut assistant,
            paper,
            KeyCode::Char(character),
            KeyModifiers::NONE,
        );
    }

    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    key(&mut assistant, paper, KeyCode::Delete, KeyModifiers::NONE);
    key(&mut assistant, paper, KeyCode::Home, KeyModifiers::NONE);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('P'),
        KeyModifiers::SHIFT,
    );
    key(&mut assistant, paper, KeyCode::End, KeyModifiers::NONE);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('?'),
        KeyModifiers::SHIFT,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);

    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], "Photons?");
}

#[test]
fn pending_chat_counts_selected_excerpts_independently_of_the_reader_page() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = vec!["E is the energy of a photon.".to_owned(); 40];
    let paper = evidence(&id, &pages, 7);

    key(
        &mut assistant,
        paper,
        KeyCode::Char('E'),
        KeyModifiers::SHIFT,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);

    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], "E");
    assert_eq!(request.input["current_pdf_page"], 7);
    assert_eq!(request.input["excerpts"].as_array().unwrap().len(), 6);

    let pending = assistant.pending_reply().unwrap();
    assert_eq!(
        pending.activity_label(40),
        "⠋ Waiting for Codex 0s  6 excerpts"
    );
}

#[test]
fn a_submitted_question_appears_in_history_and_cancel_restores_the_draft() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The paper sets a photon threshold.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let mut terminal = Terminal::new(TestBackend::new(68, 24)).unwrap();

    submit_character(&mut assistant, paper, 'q');
    let _held_request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let pending = terminal.backend().to_string();
    assert_eq!(pending.matches("› q").count(), 1);
    assert!(pending.contains("Waiting for Codex 0s  1 excerpt"));

    let activity = assistant.pending_reply().unwrap();
    assert_eq!(activity.activity_label(22), "⠋ Waiting for Codex 0s");
    assert_eq!(activity.activity_label(14), "⠋ Waiting 0s");
    assert_eq!(activity.activity_label(8), "0s");

    key(&mut assistant, paper, KeyCode::Esc, KeyModifiers::NONE);
    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let cancelled = terminal.backend().to_string();
    assert!(!cancelled.contains("Waiting"));
    assert!(cancelled.contains("› q"));
    assert!(cancelled.contains("Request cancelled."));
}

#[test]
fn tab_replies_finish_out_of_order_without_changing_the_other_conversation() {
    let (mut assistant, requests) = fake_assistant();
    let first = version(1);
    let second = version(2);
    let pages = ["Photons.".to_owned()];

    let mut explain = |id: &PaperId| {
        assistant.activate_tab(Some(id));
        let paper = evidence(id, &pages, 1);
        assistant.explain(super::ChatPaper::Ready(paper));
        requests.recv_timeout(FIXTURE_TIMEOUT).unwrap()
    };

    let earlier = explain(&first);
    let later = explain(&second);
    later.reply.send(Ok(supported("Second.", 1))).unwrap();
    finish(&mut assistant);
    assert!(assistant.turns()[0].answer.starts_with("Second."));

    assistant.activate_tab(Some(&first));
    assert!(assistant.is_pending());
    assert!(assistant.turns().is_empty());
    earlier.reply.send(Ok(supported("First.", 1))).unwrap();
    finish(&mut assistant);
    assert!(assistant.turns()[0].answer.starts_with("First."));

    assistant.activate_tab(Some(&second));
    assert_eq!(assistant.turns().len(), 1);
    assert!(assistant.turns()[0].answer.starts_with("Second."));
}

#[test]
fn pdf_quote_stays_with_its_paper_and_expands_only_on_submission() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["Measurements".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let passage = format!("{}\nlast line", "αβ ".repeat(40));

    assistant.select_paper(Some(&id));
    assistant.paste_into_draft("Existing draft");
    key(&mut assistant, paper, KeyCode::Home, KeyModifiers::NONE);
    assistant.append_pdf_quote("PDF p. 2", &passage);
    assistant.paste_into_draft("Why?");
    assert!(requests.try_recv().is_err());

    assistant.select_paper(Some(&version(2)));
    assert!(assistant.conversation().unwrap().draft.is_empty());

    assistant.select_paper(Some(&id));
    let chat = assistant.conversation().unwrap();
    assert!(chat.draft.starts_with("Existing draft\nPDF p. 2  ×\n"));
    assert!(chat.draft.ends_with("…”\nWhy?"));
    assert_eq!(chat.caret, chat.draft.len());

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(
        request.input["question"],
        format!("Existing draft\nPDF p. 2\n“{passage}”\nWhy?")
    );
}

#[test]
fn pdf_quote_keeps_its_own_line_when_typing_before_it() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["Measurements".to_owned()];
    let paper = evidence(&id, &pages, 1);

    assistant.select_paper(Some(&id));
    assistant.append_pdf_quote("PDF p. 1", "First");
    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    assistant.paste_into_draft("Why?");
    assert_eq!(
        assistant.conversation().unwrap().draft,
        "Why?\nPDF p. 1  ×\n“First”\n"
    );

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], "Why?\nPDF p. 1\n“First”\n");
}

#[test]
fn pdf_quote_separator_tracks_edits_before_adjacent_quotes() {
    let (mut assistant, _) = fake_assistant();
    let id = version(1);
    let pages = ["Measurements".to_owned()];
    let paper = evidence(&id, &pages, 1);

    assistant.select_paper(Some(&id));
    assistant.append_pdf_quote("PDF p. 1", "First");
    assistant.append_pdf_quote("PDF p. 2", "Second");

    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    assistant.paste_into_draft("Why?");
    assistant.paste_into_draft("\n");
    assert_eq!(
        assistant.conversation().unwrap().draft,
        "Why?\nPDF p. 1  ×\n“First”\nPDF p. 2  ×\n“Second”\n"
    );

    key(
        &mut assistant,
        paper,
        KeyCode::Backspace,
        KeyModifiers::NONE,
    );
    let chat = assistant.conversation_mut().unwrap();
    let first = chat.draft.find('×').unwrap();
    assert!(chat.remove_quote_at(first));
    assert_eq!(chat.draft, "Why?\nPDF p. 2  ×\n“Second”\n");

    let second = chat.draft.find('×').unwrap();
    assert!(chat.remove_quote_at(second));
    assert_eq!(chat.draft, "Why?");
}

#[test]
fn pdf_quote_removal_keeps_the_next_quote_at_the_start_of_an_empty_draft() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["Measurements".to_owned()];
    let paper = evidence(&id, &pages, 1);

    assistant.select_paper(Some(&id));
    assistant.append_pdf_quote("PDF p. 1", "First");
    assistant.append_pdf_quote("PDF p. 3", "Second");

    let chat = assistant.conversation_mut().unwrap();
    let close = chat.draft.find('×').unwrap();
    assert!(chat.remove_quote_at(close));
    assert_eq!(chat.draft, "PDF p. 3  ×\n“Second”\n");

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], "PDF p. 3\n“Second”\n");
}

#[test]
fn pdf_quote_close_ignores_the_prompt_beside_a_wrapped_button() {
    use ratatui::{Terminal, backend::TestBackend, layout::Position, style::Color};

    let (mut assistant, _) = fake_assistant();
    assistant.select_paper(Some(&version(1)));
    assistant.append_pdf_quote("PDF pp. 100–101", "Passage");

    // The two prompt cells leave exactly seventeen columns before the × wraps.
    let mut terminal = Terminal::new(TestBackend::new(19, 20)).unwrap();
    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let close = buffer
        .area
        .positions()
        .find(|&point| buffer[point].symbol() == "×")
        .unwrap();
    assert_eq!(close.x, 2);

    let gutter = Position::new(close.x - 1, close.y);
    assert!(!assistant.remove_pdf_quote(buffer.area, gutter));
    assert!(assistant.remove_pdf_quote(buffer.area, close));
}

#[test]
fn pdf_quote_close_removes_only_the_clicked_passage() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, _) = fake_assistant();
    let id = version(1);
    assistant.select_paper(Some(&id));
    assistant.paste_into_draft("Start");
    assistant.append_pdf_quote("PDF p. 1", "First");
    assistant.append_pdf_quote("PDF p. 3", "Second");
    assistant.paste_into_draft("End");

    let mut terminal = Terminal::new(TestBackend::new(32, 30)).unwrap();
    terminal
        .draw(|frame| {
            assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let close = buffer
        .area
        .positions()
        .find(|&point| buffer[point].symbol() == "×")
        .unwrap();
    assert_eq!(buffer[close].bg, crate::theme::SELECTION);
    assert!(assistant.remove_pdf_quote(buffer.area, close));

    let chat = assistant.conversation().unwrap();
    assert_eq!(chat.draft, "Start\nPDF p. 3  ×\n“Second”\nEnd");
    assert_eq!(chat.caret, chat.draft.len());

    let chat = assistant.conversation_mut().unwrap();
    let close = chat.draft.find('×').unwrap();
    assert!(chat.remove_quote_at(close));
    assert_eq!(chat.draft, "Start\nEnd");
    assert_eq!(chat.caret, chat.draft.len());
}

#[test]
fn reply_following_survives_reflow_tab_switches_and_repeated_returns() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["A telescope detected photons.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    submit_character(&mut assistant, paper, '?');
    let held = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    let progress = held.progress.unwrap();

    let draw = |assistant: &Assistant, width| {
        let mut terminal = Terminal::new(TestBackend::new(width, 15)).unwrap();
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();
        terminal.backend().to_string()
    };

    progress
        .push(r#"{"passages":[{"text":"Short reply"#)
        .unwrap();
    assert!(assistant.poll());
    assert!(draw(&assistant, 60).contains("Short reply"));
    key(&mut assistant, paper, KeyCode::Up, KeyModifiers::NONE);
    assert!(!draw(&assistant, 60).contains("Back to bottom"));

    let samples = (1..=32)
        .map(|index| format!("Sample {index} recorded ten photons."))
        .collect::<Vec<_>>()
        .join("\\n");
    let quote = "quoted words ".repeat(180);
    progress
        .push(&format!("\\n\\n> {quote}\\n\\n{samples}"))
        .unwrap();
    assert!(assistant.poll());
    assert!(draw(&assistant, 60).contains("Sample 32"));

    for _ in 0..6 {
        key(&mut assistant, paper, KeyCode::Up, KeyModifiers::NONE);
    }
    let paused = draw(&assistant, 60);
    assert!(paused.contains("↓ Back to bottom"));
    assert!(!paused.contains("New activity"));
    let first = paused.lines().find(|line| line.contains("Sample")).unwrap();
    let sample = first
        .split_once("Sample ")
        .unwrap()
        .1
        .split_once(' ')
        .unwrap()
        .0;
    let marker = format!("Sample {sample} ");

    progress.push(" ").unwrap();
    assert!(assistant.poll());
    assert!(!draw(&assistant, 60).contains("New activity"));

    assistant.activate_tab(Some(&version(2)));
    progress.push("\\nNext reading").unwrap();
    assert!(assistant.poll());
    assert!(!draw(&assistant, 60).contains("New activity"));

    assistant.activate_tab(Some(&id));
    let compact = draw(&assistant, 26);
    assert!(compact.contains(&marker), "{compact}");
    assert!(compact.contains("New activity"));
    let wide = draw(&assistant, 60);
    assert!(wide.contains(first));
    assert!(!wide.contains("Next reading"));

    key(&mut assistant, paper, KeyCode::End, KeyModifiers::NONE);
    let returned = draw(&assistant, 60);
    assert!(returned.contains("Next reading"));
    assert!(!returned.contains("Back to bottom"));

    assistant.scroll_chat(false);
    assert!(!draw(&assistant, 60).contains("New activity"));
    progress.push("\\nFinal reading").unwrap();
    assert!(assistant.poll());
    assert!(draw(&assistant, 60).contains("New activity"));

    let button = assistant.conversation().unwrap().transcript.borrow().button;
    assert!(assistant.click_back_to_bottom(button.as_position()));
    assert!(draw(&assistant, 60).contains("Final reading"));

    assistant.scroll_chat(false);
    key(&mut assistant, paper, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!assistant.is_pending());
    assert_eq!(assistant.conversation().unwrap().draft, "?");
}

#[test]
fn discarded_previews_clear_unread_activity_without_moving_history() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    for cancel in [true, false] {
        let (mut assistant, requests) = fake_assistant();
        let id = version(1);
        let pages = ["A telescope detected photons.".to_owned()];
        let paper = evidence(&id, &pages, 1);
        submit_character(&mut assistant, paper, '?');
        let first = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
        let history = "A telescope detected photons.\n\n".repeat(30);
        first.reply.send(Ok(supported(&history, 1))).unwrap();
        finish(&mut assistant);

        submit_character(&mut assistant, paper, '!');
        let second = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
        let progress = second.progress.unwrap();
        progress
            .push(r#"{"passages":[{"text":"An incomplete answer"#)
            .unwrap();
        assert!(assistant.poll());

        let mut terminal = Terminal::new(TestBackend::new(60, 15)).unwrap();
        let mut draw = |assistant: &Assistant| {
            terminal
                .draw(|frame| {
                    assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
                })
                .unwrap();
            terminal.backend().to_string()
        };
        draw(&assistant);
        for _ in 0..12 {
            assistant.scroll_chat(false);
        }
        let offset = assistant.conversation().unwrap().transcript.borrow().offset;
        assert!(!draw(&assistant).contains("New activity"));

        progress.push(" with new details").unwrap();
        assert!(assistant.poll());
        assert!(draw(&assistant).contains("New activity"));

        progress.clear();
        assert!(assistant.poll());
        let reset = draw(&assistant);
        assert!(reset.contains("↓ Back to bottom"), "{reset}");
        assert!(!reset.contains("New activity"), "{reset}");
        assert_eq!(
            assistant.conversation().unwrap().transcript.borrow().offset,
            offset,
        );

        progress
            .push(r#"{"passages":[{"text":"Another incomplete answer"#)
            .unwrap();
        assert!(assistant.poll());
        assert!(draw(&assistant).contains("New activity"));

        if cancel {
            key(&mut assistant, paper, KeyCode::Esc, KeyModifiers::NONE);
        } else {
            second.reply.send(Err(AssistantError::Unavailable)).unwrap();
            finish(&mut assistant);
        }

        let screen = draw(&assistant);
        assert!(screen.contains("↓ Back to bottom"), "{screen}");
        assert!(!screen.contains("New activity"), "{screen}");
        let chat = assistant.conversation().unwrap();
        assert_eq!(chat.transcript.borrow().offset, offset);
        assert_eq!(chat.draft, "!");
    }
}

#[test]
fn text_readiness_never_sends_a_draft_or_an_explanation_automatically() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let profile = tempfile::tempdir().unwrap();
    let cache = crate::pdf::PdfCache::new(profile.path().to_owned());
    let path = profile.path().join(format!("{id}.pdf"));
    std::fs::copy("app/tests/fixtures/continuous-pages.pdf", &path).unwrap();
    let blank = cache.open_cached(&id, false).unwrap().unwrap();
    let loading = super::ChatPaper::Reader {
        id: &id,
        title: "Example",
        current_page: 2,
        document: &blank,
    };
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);

    assistant.select_paper(Some(&id));
    assistant.paste_into_draft("  ");
    assistant.handle_chat_key(enter, Some(loading));
    assert!(assistant.notice().is_none());

    assistant.paste_into_draft("What changed");
    assistant.handle_chat_key(enter, Some(loading));
    assert_eq!(blank.pages(), ["", "", ""]);
    assert!(assistant.finish_text_loading(&blank));
    assert!(matches!(
        assistant.notice(),
        Some(super::session::Notice::NoEvidence)
    ));

    std::fs::copy("app/tests/fixtures/physical-pages.pdf", &path).unwrap();
    let document = cache.open_cached(&id, false).unwrap().unwrap();
    assistant.explain(super::ChatPaper::Reader {
        id: &id,
        title: "Example",
        current_page: 2,
        document: &document,
    });
    assistant.paste_into_draft("?");
    assert_eq!(document.pages().len(), 3);
    assert!(assistant.finish_text_loading(&document));
    assert!(!assistant.finish_text_loading(&document));
    assert!(!assistant.is_pending());
    assert!(requests.try_recv().is_err());

    let pages = ["First page".into(), "A new observation".into()];
    let ready = evidence(&id, &pages, 2);
    assistant.explain(super::ChatPaper::Ready(ready));
    let explanation = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(explanation.input["task"], "explain_current_page");
    assert_eq!(explanation.input["current_pdf_page"], 2);
    explanation
        .reply
        .send(Ok(supported("New data.", 2)))
        .unwrap();
    finish(&mut assistant);

    assistant.handle_key(enter, Some(ready));
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["question"], "  What changed?");
    assert_eq!(request.input["current_pdf_page"], 2);
    assert!(requests.try_recv().is_err());
}

#[test]
fn a_blank_page_explanation_never_sends_other_pages_as_a_substitute() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = [
        "Page one.".to_owned(),
        "  ".to_owned(),
        "Page three.".to_owned(),
    ];
    let paper = evidence(&id, &pages, 2);

    assistant.select_paper(Some(&id));
    assistant.paste_into_draft("Keep this draft");
    assistant.explain(super::ChatPaper::Ready(paper));

    assert!(!assistant.is_pending());
    assert!(requests.try_recv().is_err());
    assert_eq!(assistant.conversation().unwrap().draft, "Keep this draft");
    assert!(assistant.notice().unwrap().to_string().contains("page 2"));

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let question = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(question.input["question"], "Keep this draft");
    assert_eq!(question.input["current_page_has_text"], false);
}

#[test]
fn only_supplied_pages_can_be_cited_and_failed_turns_never_enter_history() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(2);
    let pages: Vec<_> = (1..=16).map(|page| format!("Sheet {page}")).collect();
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));
    assistant.paste_into_draft("Compare pp. 9–15.");

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let first = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(
        first.input["omitted_requested_pages"],
        serde_json::json!([15])
    );

    // Page 15 exists but was not included in this turn's evidence.
    first.reply.send(Ok(supported("Unchecked.", 15))).unwrap();
    finish(&mut assistant);
    assert!(assistant.turns().is_empty());
    assert!(matches!(
        assistant.notice(),
        Some(super::session::Notice::Failed(AssistantError::InvalidReply))
    ));

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let retry = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(retry.input, first.input);

    let limited = Answer {
        passages: vec![],
        evidence_limit: "The final requested page is missing.".to_owned(),
    };
    retry.reply.send(Ok(limited)).unwrap();
    finish(&mut assistant);

    let turn = &assistant.turns()[0];
    assert!(turn.cited_pages.is_empty());
    assert_eq!(
        turn.answer,
        "Evidence limit\nThe final requested page is missing."
    );
}

#[test]
fn restored_turns_do_not_influence_excerpt_selection_or_follow_up_history() {
    use super::prompt::Turn;

    let (mut assistant, requests) = fake_assistant();
    let id = version(2);
    let pages = vec!["Plain text".to_owned(); 15];
    let paper = evidence(&id, &pages, 1);
    let archived = Turn {
        question: "Previous private question".to_owned(),
        answer: "Previous private answer.\n[PDF p. 15]".to_owned(),
        cited_pages: vec![15],
    };
    assistant.restore_chat(&id, vec![archived]);
    assistant.select_paper(Some(&id));

    submit_character(&mut assistant, paper, '?');
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(request.input["earlier_dialogue"], serde_json::json!([]));
    assert!(!request.input.to_string().contains("private"));
    let pages = request.input["excerpts"].as_array().unwrap();
    assert!(pages.iter().all(|excerpt| excerpt["pdf_page"] != 15));
    assert_eq!(assistant.turns().len(), 1);
}

#[test]
fn typing_a_follow_up_during_a_reply_never_submits_it_automatically() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["The first three samples.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    submit_character(&mut assistant, paper, 'A');
    let pending = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();

    for character in "Why λ?".chars() {
        key(
            &mut assistant,
            paper,
            KeyCode::Char(character),
            KeyModifiers::NONE,
        );
    }
    key(&mut assistant, paper, KeyCode::Left, KeyModifiers::NONE);
    assistant.paste_into_draft("₂");
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(assistant.conversation().unwrap().draft, "Why λ₂?");
    assert_eq!(assistant.pending_question(), Some("A"));
    assert!(requests.try_recv().is_err());

    pending.reply.send(Ok(supported("Three.", 1))).unwrap();
    finish(&mut assistant);
    assert!(requests.try_recv().is_err());
    assert_eq!(assistant.turns()[0].question, "A");
    assert_eq!(assistant.conversation().unwrap().draft, "Why λ₂?");

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let next = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(next.input["question"], "Why λ₂?");
    assert_eq!(next.input["earlier_dialogue"][0]["question"], "A");
}

#[test]
fn interruption_restores_quotes_and_keeps_new_pastes_editable_without_resending() {
    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["Evidence on page one.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    assistant.select_paper(Some(&id));
    let original = "α".repeat(1_001);
    let next = "β".repeat(1_001);

    assistant.append_pdf_quote("PDF p. 1", "A precise measurement.");
    assistant.paste_into_draft(&original);
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let cancelled = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    let original_question = format!("PDF p. 1\n“A precise measurement.”\n{original}");
    assert_eq!(cancelled.input["question"], original_question);

    assistant.paste_into_draft("Another measurement ");
    assistant.paste_into_draft(&next);
    key(
        &mut assistant,
        paper,
        KeyCode::Char('c'),
        KeyModifiers::CONTROL,
    );
    assert!(!assistant.is_pending());
    let _ = cancelled.reply.send(Ok(supported("Late answer.", 1)));
    assistant.poll();

    let chat = assistant.conversation().unwrap();
    assert!(chat.draft.contains("PDF p. 1  ×"));
    assert!(chat.draft.ends_with("[Pasted Content 1001 chars] #2"));
    assert!(!chat.draft.contains('β'));
    assert!(assistant.turns().is_empty());
    assert!(requests.try_recv().is_err());

    key(
        &mut assistant,
        paper,
        KeyCode::Backspace,
        KeyModifiers::NONE,
    );
    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let retry = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert_eq!(
        retry.input["question"],
        format!("{original_question}\nAnother measurement ")
    );
}

#[test]
fn pending_follow_ups_and_errors_stay_in_their_own_edition() {
    let (mut assistant, requests) = fake_assistant();
    let original = version(1);
    let revision = version(2);
    let first_pages = ["Original evidence.".to_owned()];
    let second_pages = ["Revised evidence.".to_owned()];
    let first = evidence(&original, &first_pages, 1);
    let second = evidence(&revision, &second_pages, 1);

    submit_character(&mut assistant, first, 'A');
    let held = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assistant.paste_into_draft("First follow-up");
    assistant.activate_tab(Some(&revision));
    submit_character(&mut assistant, second, 'B');
    let newer = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assistant.paste_into_draft("Second follow-up");

    assert_eq!(newer.input["paper_version"], "2611.01234v2");
    assert!(!newer.input.to_string().contains("Original"));
    assert_eq!(newer.input["earlier_dialogue"], serde_json::json!([]));
    held.reply.send(Err(AssistantError::TimedOut)).unwrap();
    newer
        .reply
        .send(Ok(supported("Revised result.", 1)))
        .unwrap();
    finish(&mut assistant);

    assert_eq!(assistant.conversation().unwrap().draft, "Second follow-up");
    assert!(assistant.notice().is_none());
    assert_eq!(assistant.turns()[0].question, "B");

    assistant.activate_tab(Some(&original));
    finish(&mut assistant);
    assert_eq!(
        assistant.conversation().unwrap().draft,
        "A\nFirst follow-up"
    );
    assert!(assistant.turns().is_empty());
    assert!(matches!(
        assistant.notice(),
        Some(super::session::Notice::Failed(AssistantError::TimedOut))
    ));
}

#[test]
fn a_clipped_chat_citation_cannot_open_or_submit_the_draft_on_enter() {
    use super::{CitationKey, prompt::Turn};
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    assistant.select_paper(Some(&id));
    assistant.restore_chat(
        &id,
        vec![Turn {
            question: "Where?".to_owned(),
            answer: "Measured on the ridge.\n[PDF p. 1]".to_owned(),
            cited_pages: vec![1],
        }],
    );
    assistant.paste_into_draft("Keep me");

    let draw = |assistant: &Assistant, width, height| {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();

        terminal.backend().to_string()
    };

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    for (width, height) in [(7, 20), (46, 2)] {
        assert!(draw(&assistant, 46, 20).contains("[p. 1]"));
        assistant.move_citation_focus(true);
        assert!(!draw(&assistant, width, height).contains("[p. 1]"));
        assert!(matches!(
            assistant.citation_key(enter),
            CitationKey::Handled
        ));
        assert_eq!(assistant.conversation().unwrap().draft, "Keep me");
        assert!(requests.try_recv().is_err());
    }

    draw(&assistant, 46, 20);
    assistant.move_citation_focus(true);
    draw(&assistant, 46, 20);
    assert!(matches!(
        assistant.citation_key(enter),
        CitationKey::Open(page) if page.get() == 1
    ));
}

#[test]
fn a_long_transcript_has_a_draggable_track_separate_from_the_draft() {
    use super::prompt::Turn;
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, _) = fake_assistant();
    let id = version(1);
    let turn = Turn {
        question: "What happened?".to_owned(),
        answer: format!("First line\n{}Last line\n[PDF p. 1]", "Detail\n".repeat(40)),
        cited_pages: vec![1],
    };
    assistant.select_paper(Some(&id));
    assistant.restore_chat(&id, vec![turn]);
    assistant.paste_into_draft("Still editing");

    let mut terminal = Terminal::new(TestBackend::new(54, 21)).unwrap();
    let mut draw = |assistant: &Assistant| {
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();

        terminal.backend().clone()
    };
    let top = draw(&assistant);
    let track: Vec<_> = top
        .buffer()
        .area
        .positions()
        .filter(|&point| matches!(top.buffer()[point].symbol(), "▐" | "▕"))
        .map(|point| (point.x, point.y))
        .collect();
    let &(column, first) = track.first().expect("overflowing chat has a track");
    let &(_, last) = track.last().unwrap();
    assert!(top.to_string().contains("First line"));

    let mouse = |kind, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let left = MouseButton::Left;
    assert!(assistant.handle_chat_scroll(mouse(MouseEventKind::Down(left), first)));
    assert!(assistant.handle_chat_scroll(mouse(MouseEventKind::Drag(left), last)));
    assert!(assistant.handle_chat_scroll(mouse(MouseEventKind::Up(left), last)));

    let bottom = draw(&assistant).to_string();
    assert!(bottom.contains("Last line") && bottom.contains("Still editing"));
    assert!(!bottom.contains("First line"));
    assert!(assistant.handle_chat_scroll(mouse(MouseEventKind::Down(left), first)));
    assert!(draw(&assistant).to_string().contains("First line"));
    assert_eq!(assistant.conversation().unwrap().draft, "Still editing");
}

#[test]
fn reflow_and_an_archive_merge_do_not_reuse_another_editions_rendered_turns() {
    use super::prompt::Turn;
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, _) = fake_assistant();
    let first = version(1);
    let second = version(2);
    let turn = |label: &str, page| Turn {
        question: label.to_owned(),
        answer: format!("Source {label}\n[PDF p. {page}]"),
        cited_pages: vec![page],
    };
    assistant.restore_chat(&first, vec![turn("Orion", 1)]);
    assistant.restore_chat(&second, vec![turn("Lyra", 2)]);

    let draw = |assistant: &Assistant, width| {
        let mut terminal = Terminal::new(TestBackend::new(width, 32)).unwrap();
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), Some(1), true, Color::Blue, Color::Gray);
            })
            .unwrap();
        terminal.backend().to_string()
    };

    assistant.activate_tab(Some(&first));
    assert!(draw(&assistant, 42).contains("Source Orion"));
    assistant.activate_tab(Some(&second));
    let switched = draw(&assistant, 42);
    assert!(switched.contains("Source Lyra") && !switched.contains("Orion"));

    assistant.activate_tab(Some(&first));
    assert!(draw(&assistant, 32).contains("Source Orion"));
    assistant.restore_chat(&first, vec![turn("Pegasus", 3)]);
    let merged = draw(&assistant, 32);
    assert!(merged.contains("Source Orion") && merged.contains("Source Pegasus"));
    assert!(!merged.contains("Lyra") && !merged.contains("[p. 2]"));
}

#[test]
fn level_feedback_expires_without_changing_the_selected_skill() {
    let mut assistant = Assistant::default();
    assistant.select_paper(Some(&version(1)));
    assistant.change_level(true);
    let chat = assistant.conversation_mut().unwrap();
    assert!(chat.level_changed.is_some());
    chat.level_changed = Some(Instant::now() - Duration::from_secs(4));

    assert!(assistant.poll());
    assert!(assistant.conversation().unwrap().level_changed.is_none());
    assert_eq!(assistant.level_override().unwrap().label(), "Advanced");
}

#[test]
fn empty_chat_crow_yields_to_suggestions_and_the_first_exchange() {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    let (mut assistant, requests) = fake_assistant();
    let id = version(1);
    let pages = ["A telescope detected photons.".to_owned()];
    let paper = evidence(&id, &pages, 1);
    let mut terminal = Terminal::new(TestBackend::new(50, 32)).unwrap();
    let mut draw = |assistant: &Assistant, page| {
        assistant
            .crow
            .begin_frame(crate::theme::ThemeName::Texo, false);
        terminal
            .draw(|frame| {
                assistant.draw(frame, frame.area(), page, true, Color::Blue, Color::Gray);
            })
            .unwrap();

        let screen = terminal.backend().to_string();
        let visible = screen.contains('█');
        assert_eq!(
            assistant
                .crow
                .needs_redraw(Instant::now() + Duration::from_secs(5)),
            visible
        );
        screen
    };

    assert!(draw(&assistant, None).contains("No paper open"));
    assistant.select_paper(Some(&id));
    assert!(draw(&assistant, Some(1)).contains('█'));
    key(
        &mut assistant,
        paper,
        KeyCode::Char('/'),
        KeyModifiers::NONE,
    );
    assert!(assistant.command_suggestions_open());
    assert!(!draw(&assistant, Some(1)).contains('█'));
    key(
        &mut assistant,
        paper,
        KeyCode::Backspace,
        KeyModifiers::NONE,
    );

    assistant.paste_into_draft("What was detected?");
    let draft = draw(&assistant, Some(1));
    assert!(draft.contains("What was detected?"));
    assert!(draft.contains('█'));

    key(&mut assistant, paper, KeyCode::Enter, KeyModifiers::NONE);
    let request = requests.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    assert!(!draw(&assistant, Some(1)).contains('█'));

    request.reply.send(Ok(supported("Photons.", 1))).unwrap();
    finish(&mut assistant);
    let reply = draw(&assistant, Some(1));
    assert!(reply.contains("Photons."));
    assert!(!reply.contains('█'));

    assistant.select_paper(Some(&version(2)));
    assert!(draw(&assistant, Some(1)).contains('█'));
}
