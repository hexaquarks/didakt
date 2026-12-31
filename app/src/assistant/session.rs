use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::future::{Future, ready};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use lru::LruCache;
use ratatui::{
    Frame,
    layout::{Position, Rect},
};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::oneshot::{self, Receiver, error::TryRecvError};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::task::JoinSet;

use crate::loading;
use crate::paper::PaperId;
use crate::pdf::{PdfDocument, TextState};
use crate::scrollbar::{ListScroll, Scroll};

use super::AnswerProgress;
use super::answer_progress::preview_markdown;
use super::commands::{Command, SlashCommand, Suggestions};
use super::panel::{Transcript, partial_reply_has_body};
use super::prompt::{
    Action, AssistantPrompt, ExplanationLevel, PaperEvidence, Turn, build_prompt, page_has_text,
};
use super::provider::{AssistantError, AssistantTransport, render_answer};
use super::provider_login::{LoginPoll, ProviderDialog};
use super::provider_profile::Provider;
use super::provider_settings::{ProviderSettings, check_profile};
use super::usage::Usage;

const MAX_CACHED_FINDINGS: NonZeroUsize = NonZeroUsize::new(16).unwrap();
const MAX_IDLE_COMMAND_BYTES: usize = 32;
const LEVEL_FEEDBACK_DURATION: Duration = Duration::from_secs(3);

/// Updates produced by a paper's request. Only a finalized turn belongs in saved conversation history.
#[derive(Debug, PartialEq, Eq)]
pub enum ReplyUpdate {
    /// Replaces the current in-progress Markdown for this paper.
    Partial {
        paper_id: PaperId,
        markdown: String,
    },
    Finalized {
        paper_id: PaperId,
        provider: Provider,
        turn: crate::conversation_storage::CompletedTurn,
    },
    Cancelled {
        paper_id: PaperId,
    },
    Failed {
        paper_id: PaperId,
        error: AssistantError,
    },
}

// The serialized Findings input includes the edition, title and exact evidence sent.
// Replacing an abstract with PDF excerpts must always trigger a fresh answer.
type FindingsCache = Arc<Mutex<LruCache<String, RenderedAnswer>>>;

#[derive(Clone, Copy)]
pub(crate) enum ChatPaper<'a> {
    Reader {
        id: &'a PaperId,
        title: &'a str,
        current_page: usize,
        document: &'a PdfDocument,
    },
    Ready(PaperEvidence<'a>),
}

impl<'a> ChatPaper<'a> {
    fn id(self) -> &'a PaperId {
        match self {
            Self::Reader { id, .. } => id,
            Self::Ready(paper) => paper.id,
        }
    }

    fn request_evidence(self) -> Result<PaperEvidence<'a>, Notice> {
        match self {
            Self::Ready(paper) => Ok(paper),
            Self::Reader {
                id,
                title,
                current_page,
                document,
            } => {
                let pages = match document.text_state() {
                    TextState::Ready(pages) => pages,
                    TextState::Loading => return Err(Notice::LoadingText),
                    TextState::Replaced => return Err(Notice::PdfReplaced),
                    TextState::Failed if document.retry_text() => return Err(Notice::RetryingText),
                    TextState::Failed => return Err(Notice::TextFailed),
                };

                Ok(PaperEvidence {
                    id,
                    title,
                    current_page,
                    pages,
                })
            }
        }
    }
}

pub(crate) enum ChatKey {
    Ignored,
    Handled,
    ChooseLevel,
}

#[derive(Default)]
pub struct Assistant {
    pub(crate) default_level: ExplanationLevel,
    pub(super) usage: Usage,
    login_usage: JoinSet<Option<Usage>>,
    findings_cache: Option<FindingsCache>,
    active_paper: Option<PaperId>,
    pub(crate) crow: super::panel::crow::Crow,
    pub(super) selection: RefCell<super::panel::selection::ChatSelection>,
    pub(super) citations: RefCell<super::citations::Citations>,
    conversations: HashMap<PaperId, Conversation>,
    pending: HashMap<PaperId, PendingReply>,
    reply_updates: Vec<ReplyUpdate>,
    runtime: Option<Runtime>,
    transport: Option<Arc<dyn AssistantTransport>>,
    providers: ProviderSettings,
    pub(super) suggestions: Suggestions,
    idle_command: String,
    provider_dialog: Option<ProviderDialog>,
}

impl Assistant {
    pub fn new(transport: impl AssistantTransport) -> Self {
        Self {
            transport: Some(Arc::new(transport)),
            ..Self::default()
        }
    }

    pub(crate) fn with_profile(path: PathBuf) -> Self {
        Self {
            providers: ProviderSettings::load(path),
            ..Self::default()
        }
    }

    pub(crate) fn set_transport(&mut self, transport: impl AssistantTransport) {
        self.findings_cache = None;
        self.transport = Some(Arc::new(transport));
    }

    pub(crate) fn level_override(&self) -> Option<ExplanationLevel> {
        self.conversation()?.selected_level
    }

    pub(crate) fn select_level(&mut self, level: Option<ExplanationLevel>) {
        self.edit(|chat| chat.set_level(level));
    }

    pub(crate) fn set_default_level(&mut self, level: ExplanationLevel) {
        if self.default_level == level {
            return;
        }

        self.default_level = level;
        if self.is_pending() {
            return;
        }

        if let Some(chat) = self.conversation_mut()
            && chat.selected_level.is_none()
        {
            chat.level_changed = Some(Instant::now());
        }
    }

    pub fn model_label(&self) -> &str {
        match &self.providers.profile {
            Ok(profile) if profile.provider == Provider::Disconnected => "Not connected",
            Ok(profile) => super::provider_api::model_label(profile.provider, &profile.model),
            Err(_) => "Provider preferences unavailable",
        }
    }

    pub fn select_paper(&mut self, paper: Option<&PaperId>) {
        if self.active_paper.as_ref() == paper {
            return;
        }

        self.cancel();
        self.activate_tab(paper);
    }

    /// Tab switches leave requests running for the edition that started them.
    pub(crate) fn activate_tab(&mut self, paper: Option<&PaperId>) {
        if self.active_paper.as_ref() == paper {
            return;
        }

        if let Some(chat) = self.conversation_mut() {
            chat.transcript.get_mut().leave_tab();
            chat.level_changed = None;
            if matches!(chat.notice, Some(Notice::TextReady)) {
                chat.notice = None;
            }
        }

        self.clear_usage();
        self.active_paper = paper.cloned();
        self.selection.take();
        self.citations.take();
        self.suggestions = Suggestions::default();

        if let Some(id) = paper {
            self.conversations.entry(id.clone()).or_default();
        }
    }

    /// Returns true when the assistant owns the key, including ordinary characters in its composer.
    pub fn handle_key(&mut self, key: KeyEvent, paper: Option<PaperEvidence<'_>>) -> bool {
        !matches!(
            self.handle_chat_key(key, paper.map(ChatPaper::Ready)),
            ChatKey::Ignored
        )
    }

    pub(crate) fn handle_chat_key(
        &mut self,
        key: KeyEvent,
        paper: Option<ChatPaper<'_>>,
    ) -> ChatKey {
        if key.kind == KeyEventKind::Release {
            return ChatKey::Ignored;
        }
        self.select_paper(paper.map(ChatPaper::id));
        if !self.is_pending()
            && let Some(action) = self.handle_command(key)
        {
            return action;
        }

        let Some(paper) = paper else {
            return if self.edit_idle_command(key) {
                ChatKey::Handled
            } else {
                ChatKey::Ignored
            };
        };

        match (key.code, key.modifiers) {
            (KeyCode::Esc, KeyModifiers::NONE) | (KeyCode::Char('c'), KeyModifiers::CONTROL)
                if self.is_pending() =>
            {
                self.cancel();
            }
            (KeyCode::Esc, KeyModifiers::NONE) if self.return_to_bottom() => {}
            (KeyCode::End, KeyModifiers::NONE) if self.is_pending() && self.return_to_bottom() => {}
            (KeyCode::Char('c'), KeyModifiers::CONTROL)
                if key.kind == KeyEventKind::Press
                    && self
                        .conversation()
                        .is_some_and(|conversation| !conversation.draft.is_empty()) =>
            {
                self.edit_draft(Conversation::clear_draft);
            }
            (KeyCode::Char('j'), KeyModifiers::CONTROL) => {
                self.edit_draft(|conversation| {
                    conversation.insert_text("\n");
                });
            }
            (KeyCode::Enter, KeyModifiers::NONE) => {
                if key.kind == KeyEventKind::Press {
                    self.request(paper, RequestKind::Question);
                }
            }
            (arrow @ (KeyCode::Left | KeyCode::Right), KeyModifiers::NONE) => {
                let forward = arrow == KeyCode::Right;
                let default_level = self.default_level;
                let pending = self.is_pending();
                self.edit_draft(|chat| {
                    if !pending || !chat.draft.is_empty() {
                        chat.edit_or_cycle_level(forward, default_level);
                    }
                });
            }
            (arrow @ (KeyCode::Up | KeyCode::Down), KeyModifiers::NONE) => {
                let down = arrow == KeyCode::Down;
                if !self
                    .conversation_mut()
                    .is_some_and(|chat| chat.move_vertically(down))
                {
                    self.scroll_chat(down);
                }
            }
            (KeyCode::Backspace, KeyModifiers::NONE) => self.edit_draft(|conversation| {
                conversation.delete_grapheme(false);
            }),
            (KeyCode::Delete, KeyModifiers::NONE) => self.edit_draft(|conversation| {
                conversation.delete_grapheme(true);
            }),
            (KeyCode::Home, KeyModifiers::NONE) => self.edit_draft(|conversation| {
                let start = conversation.draft[..conversation.caret]
                    .rfind('\n')
                    .map_or(0, |newline| newline + 1);
                conversation.caret = conversation.paste_boundary(start, false);
            }),
            (KeyCode::End, KeyModifiers::NONE) => self.edit_draft(|conversation| {
                let offset = conversation.draft[conversation.caret..]
                    .find('\n')
                    .unwrap_or(conversation.draft.len() - conversation.caret);
                conversation.caret = conversation.paste_boundary(conversation.caret + offset, true);
            }),
            (KeyCode::Char(character), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                self.edit_draft(|conversation| conversation.push_character(character));
            }
            _ => return ChatKey::Ignored,
        }

        ChatKey::Handled
    }

    pub(crate) fn append_pdf_quote(&mut self, source: &str, passage: &str) {
        self.clear_chat_selection();
        self.clear_citation_focus();
        self.edit(|conversation| conversation.append_quote(source, passage));
    }

    pub(crate) fn paste_into_draft(&mut self, text: &str) {
        self.clear_chat_selection();
        self.clear_citation_focus();

        self.edit_draft(|conversation| conversation.insert_paste(text));
    }

    pub(crate) fn provider_dialog_open(&self) -> bool {
        self.provider_dialog.is_some()
    }

    pub(crate) fn model_picker_open(&self) -> bool {
        self.provider_dialog
            .as_ref()
            .is_some_and(ProviderDialog::picking_model)
    }

    pub(crate) fn saving_model(&self) -> bool {
        self.provider_dialog
            .as_ref()
            .is_some_and(ProviderDialog::saving_model)
    }

    pub(crate) fn accepts_provider_paste(&self) -> bool {
        self.provider_dialog
            .as_ref()
            .is_some_and(ProviderDialog::accepts_key_paste)
    }

    pub(crate) fn handle_provider_dialog(&mut self, event: Event) -> bool {
        let Some(dialog) = self.provider_dialog.as_mut() else {
            return false;
        };
        let Some(runtime) = &self.runtime else {
            self.provider_dialog = None;
            return true;
        };
        if dialog.handle(event, &self.providers, runtime) {
            self.provider_dialog = None;
        }

        true
    }

    pub(crate) fn hover_provider_actions(&self, frame: &mut Frame, hover: &crate::theme::Hover) {
        if let Some(dialog) = &self.provider_dialog {
            dialog.hover_actions(frame, hover);
        }
    }

    pub(crate) fn draw_provider_dialog(&self, frame: &mut Frame, chat: Rect) {
        if let Some(dialog) = &self.provider_dialog {
            dialog.draw(frame, chat, self.model_label(), self.usage);
        }
    }

    pub(crate) fn draw_command_suggestions(&self, frame: &mut Frame, chat: Rect) {
        if chat.is_empty() || self.idle_command.is_empty() || self.is_pending() {
            return;
        }

        let mut menu = chat;
        menu.height -= 1;
        let input = Rect::new(chat.x, menu.bottom(), chat.width, 1);
        let draft = format!(" › {}", self.idle_command);
        frame.render_widget(
            ratatui::text::Line::styled(draft, crate::theme::text()),
            input,
        );

        self.suggestions.draw(frame, menu, &self.idle_command, 1);
    }

    pub(crate) fn has_draft(&self) -> bool {
        !self.command_draft().is_empty()
    }

    pub(crate) fn can_submit_draft(&self) -> bool {
        !self.is_pending() && !self.command_draft().trim().is_empty()
    }

    pub(crate) fn select_clicked_command(&mut self, mouse: MouseEvent) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind};

        if mouse.kind != MouseEventKind::Down(MouseButton::Left) || !self.command_suggestions_open()
        {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        let draft = self.command_draft().to_owned();
        self.suggestions.select_at(point, &draft)
    }

    pub(crate) fn handle_command_mouse(&mut self, mouse: MouseEvent) -> bool {
        if !self.command_suggestions_open() {
            return false;
        }

        let draft = self.command_draft().to_owned();
        self.suggestions.mouse(mouse, &draft)
    }

    pub(crate) fn handle_chat_scroll(&mut self, mouse: MouseEvent) -> bool {
        if !self.command_suggestions_open()
            && let Some(chat) = self.conversation_mut()
            && let Some(action) = chat.transcript.get_mut().scrollbar.mouse(mouse)
        {
            self.clear_citation_focus();
            if let Scroll::To(window) = action {
                self.set_chat_scroll(window.start);
            }
            return true;
        }

        let Some(chat) = self.conversation_mut() else {
            return false;
        };

        let scroll = chat.draft_scroll.get_mut();
        if let Some(action) = scroll.mouse(mouse) {
            if matches!(action, Scroll::To(_)) {
                scroll.keep_viewport();
            }
            return true;
        }

        scroll.wheel(mouse)
    }

    pub(crate) fn cancel_list_drag(&mut self) {
        if let Some(chat) = self.conversation_mut() {
            chat.draft_scroll.get_mut().cancel_drag();
            chat.transcript.get_mut().scrollbar.cancel_drag();
        }

        self.suggestions.cancel_drag();
        if let Some(dialog) = &mut self.provider_dialog {
            dialog.cancel_drag();
        }
    }

    pub(crate) fn choose_model(&mut self) {
        if !self.is_pending() {
            self.provider_dialog = Some(self.open_provider_dialog(Command::Model));
        }
    }

    pub(crate) fn command_suggestions_open(&self) -> bool {
        !self.is_pending() && self.suggestions.open(self.command_draft())
    }

    fn command_draft(&self) -> &str {
        self.conversation()
            .map_or(self.idle_command.as_str(), |conversation| {
                conversation.draft.as_str()
            })
    }

    fn handle_command(&mut self, key: KeyEvent) -> Option<ChatKey> {
        let code = match (key.code, key.modifiers) {
            (KeyCode::Char('n'), KeyModifiers::CONTROL) => KeyCode::Down,
            (KeyCode::Char('p'), KeyModifiers::CONTROL) => KeyCode::Up,
            (code, KeyModifiers::NONE) => code,
            _ => return None,
        };

        if self
            .conversation()
            .is_some_and(|chat| !chat.pastes.is_empty())
        {
            return None;
        }

        let draft = self.command_draft();
        let is_command = !draft.contains('\n') && draft.trim_start().starts_with('/');
        let menu_open = self.suggestions.open(draft);

        match code {
            KeyCode::Up | KeyCode::Down if menu_open => {
                let draft = draft.to_owned();
                self.suggestions.advance(&draft, code == KeyCode::Down);
            }
            KeyCode::Esc if menu_open => self.suggestions.dismiss(),
            KeyCode::Tab if menu_open => {
                if let Some(command) = self.suggestions.selected(draft) {
                    self.set_command_draft(command.name());
                }
            }
            KeyCode::Enter if is_command && key.kind == KeyEventKind::Press => {
                let command = self.suggestions.selected(draft);
                self.set_command_draft("");
                if command == Some(SlashCommand::Level) && self.conversation().is_some() {
                    return Some(ChatKey::ChooseLevel);
                }

                self.provider_dialog = Some(match command {
                    Some(SlashCommand::Level) => {
                        ProviderDialog::message("Open a paper to choose an explanation level.")
                    }
                    Some(SlashCommand::Provider(command)) => self.open_provider_dialog(command),
                    None => ProviderDialog::message(
                        "Unknown command. Use /login, /logout, /model or /level.",
                    ),
                });
            }
            _ => return None,
        }

        Some(ChatKey::Handled)
    }

    fn open_provider_dialog(&mut self, command: Command) -> ProviderDialog {
        if let Err(error) = self.ensure_runtime() {
            return ProviderDialog::message(error.to_string());
        }
        if command == Command::Login {
            if self.providers.refresh() {
                self.reset_provider_history();
            }
        } else if !self.providers.is_current() {
            return ProviderDialog::message(AssistantError::ProviderPreferencesChanged.to_string());
        }

        let runtime = self
            .runtime
            .as_ref()
            .expect("provider runtime was initialized");
        ProviderDialog::open(command, &self.providers, runtime)
    }

    fn set_command_draft(&mut self, draft: &str) {
        if let Some(conversation) = self.conversation_mut() {
            conversation.clear_draft();
            draft.clone_into(&mut conversation.draft);
            conversation.caret = draft.len();
        } else {
            draft.clone_into(&mut self.idle_command);
        }
        self.suggestions = Suggestions::default();
    }

    fn edit_idle_command(&mut self, key: KeyEvent) -> bool {
        match (key.code, key.modifiers) {
            (KeyCode::Char(character), KeyModifiers::NONE | KeyModifiers::SHIFT)
                if (character == '/' || !self.idle_command.is_empty())
                    && self.idle_command.len() + character.len_utf8() <= MAX_IDLE_COMMAND_BYTES =>
            {
                self.idle_command.push(character);
            }
            (KeyCode::Backspace, KeyModifiers::NONE) if !self.idle_command.is_empty() => {
                self.idle_command.pop();
            }
            _ => return false,
        }
        self.suggestions = Suggestions::default();

        true
    }

    pub(crate) fn any_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn is_pending(&self) -> bool {
        self.pending_reply().is_some()
    }

    pub(super) fn pending_question(&self) -> Option<&str> {
        self.pending_reply()
            .map(|pending| pending.question.as_str())
    }

    pub(super) fn pending_answer(&self) -> Option<&str> {
        self.pending_reply()?.reply.preview()
    }

    pub(super) fn pending_reply(&self) -> Option<&PendingReply> {
        self.pending.get(self.active_paper.as_ref()?)
    }

    pub(crate) fn advance_progress(&mut self, now: Instant) -> bool {
        self.active_paper
            .as_ref()
            .and_then(|id| self.pending.get_mut(id))
            .is_some_and(|pending| pending.reply.advance_progress(now))
    }

    /// Advance provider tasks and report whether the assistant needs to redraw.
    pub fn poll(&mut self) -> bool {
        self.poll_with_reply_updates(|_| {})
    }

    /// Advance provider tasks and deliver reply updates in order.
    pub fn poll_with_reply_updates(&mut self, mut on_update: impl FnMut(ReplyUpdate)) -> bool {
        let profile_changed = self.poll_provider_dialog();
        let usage_changed = self.poll_login_usage();
        self.poll_reply();

        let reply_changed = !self.reply_updates.is_empty();
        for update in self.reply_updates.drain(..) {
            on_update(update);
        }

        let expired = self.usage.expire(SystemTime::now());
        let feedback_expired = self.conversation_mut().is_some_and(|chat| {
            chat.level_changed
                .take_if(|changed| changed.elapsed() >= LEVEL_FEEDBACK_DURATION)
                .is_some()
        });

        profile_changed || usage_changed || reply_changed || expired || feedback_expired
    }

    fn poll_provider_dialog(&mut self) -> bool {
        let (Some(dialog), Some(runtime)) = (self.provider_dialog.as_mut(), self.runtime.as_ref())
        else {
            return false;
        };
        match dialog.poll(&mut self.providers, runtime) {
            LoginPoll::Idle => false,
            LoginPoll::Redraw => true,
            LoginPoll::ModelSelected => {
                self.clear_usage();
                self.findings_cache = None;
                self.provider_dialog = None;
                true
            }
            LoginPoll::ConnectionChanged => {
                self.reset_provider_history();
                self.refresh_login_usage();
                true
            }
        }
    }

    fn refresh_login_usage(&mut self) {
        let (Ok(profile), Some(runtime)) = (&self.providers.profile, &self.runtime) else {
            return;
        };
        if profile.provider != Provider::Codex {
            return;
        }

        let codex = self.providers.backends.codex.clone();
        let profile = profile.clone();
        let path = self.providers.path.clone();

        self.login_usage.spawn_on(
            async move {
                check_profile(path.as_deref(), &profile).ok()?;
                codex.login_usage().await
            },
            runtime.handle(),
        );
    }

    fn poll_login_usage(&mut self) -> bool {
        let Some(Ok(Some(usage))) = self.login_usage.try_join_next() else {
            return false;
        };

        if !self.providers.is_current() {
            return false;
        }

        self.usage = usage;
        true
    }

    fn clear_usage(&mut self) {
        // Drop both in-flight and completed reads before another login or reply can use the row.
        self.login_usage = JoinSet::new();
        self.usage = Usage::default();

        // Background replies may finish after the reader switches away and back.
        for pending in self.pending.values_mut() {
            pending.show_usage = false;
        }
    }

    fn reset_provider_history(&mut self) {
        self.clear_usage();
        self.findings_cache = None;
        let pending_ids: Vec<_> = self.pending.keys().cloned().collect();
        for id in pending_ids {
            self.cancel_tab(&id);
        }

        // Keep completed turns readable while excluding them from a new account's requests.
        for conversation in self.conversations.values_mut() {
            conversation.history_start = conversation.turns.len();
        }
    }

    fn poll_reply(&mut self) {
        self.pending.retain(|id, pending| {
            let conversation = self
                .conversations
                .get_mut(id)
                .expect("request has a conversation");

            let Some(outcome) = pending.reply.poll_result() else {
                if let Some((markdown, added_text)) = pending.reply.poll_preview() {
                    let transcript = conversation.transcript.get_mut();
                    if markdown.is_empty() {
                        transcript.discard_preview_activity();
                    } else if added_text {
                        transcript.note_preview_activity();
                    }

                    self.reply_updates.push(ReplyUpdate::Partial {
                        paper_id: id.clone(),
                        markdown: markdown.to_owned(),
                    });
                }

                return true;
            };

            let paper_id = pending.paper_id.clone();
            let update = match outcome {
                Ok((answer, cited_pages)) => {
                    if pending.show_usage {
                        self.usage = pending.reply.usage;
                    }

                    let turn = Turn {
                        question: pending.question.clone(),
                        answer,
                        cited_pages,
                    };

                    conversation
                        .transcript
                        .get_mut()
                        .finish_reply(&turn, &pending.reply.markdown);
                    conversation.turns.push(turn.clone());

                    ReplyUpdate::Finalized {
                        paper_id,
                        provider: pending.provider,
                        turn,
                    }
                }
                Err(error) => {
                    conversation.transcript.get_mut().discard_preview_activity();
                    pending.restore_draft(conversation);
                    conversation.notice = Some(Notice::Failed(error));
                    ReplyUpdate::Failed { paper_id, error }
                }
            };
            self.reply_updates.push(update);
            false
        });
    }

    pub(super) fn conversation(&self) -> Option<&Conversation> {
        self.active_paper
            .as_ref()
            .and_then(|id| self.conversations.get(id))
    }

    pub(super) fn turns(&self) -> &[Turn] {
        self.conversation()
            .map(|conversation| conversation.turns.as_slice())
            .unwrap_or(&[])
    }

    pub(super) fn notice(&self) -> Option<Notice> {
        self.conversation()
            .and_then(|conversation| conversation.notice)
    }

    fn cancel(&mut self) {
        if let Some(id) = self.active_paper.clone() {
            self.cancel_tab(&id);
        }
    }

    pub(crate) fn cancel_tab(&mut self, id: &PaperId) {
        if let Some(mut pending) = self.pending.remove(id) {
            let conversation = self
                .conversations
                .get_mut(&pending.paper_id)
                .expect("request has a conversation");
            conversation.transcript.get_mut().discard_preview_activity();
            pending.restore_draft(conversation);
            conversation.notice = Some(Notice::Cancelled);
            self.reply_updates.push(ReplyUpdate::Cancelled {
                paper_id: pending.paper_id.clone(),
            });
        }
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Conversation)) {
        if self.is_pending() {
            return;
        }
        self.edit_draft(edit);
    }

    fn edit_draft(&mut self, edit: impl FnOnce(&mut Conversation)) {
        if let Some(conversation) = self.conversation_mut() {
            if matches!(conversation.notice, Some(Notice::TextReady)) {
                conversation.notice = None;
            }

            conversation.preferred_column = None;
            conversation.draft_scroll.get_mut().reveal_selection();
            edit(conversation);
        }
        self.suggestions = Suggestions::default();
    }

    pub(crate) fn citation_paper(&self) -> Option<&PaperId> {
        self.active_paper.as_ref()
    }

    pub(crate) fn click_back_to_bottom(&mut self, point: Position) -> bool {
        self.conversation()
            .is_some_and(|chat| chat.transcript.borrow().button.contains(point))
            && self.return_to_bottom()
    }

    fn return_to_bottom(&mut self) -> bool {
        let Some(chat) = self.conversation_mut() else {
            return false;
        };
        let transcript = chat.transcript.get_mut();
        if !transcript.paused() {
            return false;
        }

        transcript.follow();
        self.clear_citation_focus();
        true
    }

    pub(crate) fn set_chat_scroll(&mut self, offset: usize) {
        if let Some(chat) = self.conversation_mut() {
            chat.transcript.get_mut().scroll_to(offset);
        }
    }

    pub(crate) fn scroll_chat(&mut self, down: bool) {
        self.clear_citation_focus();
        if let Some(chat) = self.conversation_mut() {
            let transcript = chat.transcript.get_mut();
            let offset = if down {
                transcript.offset + 1
            } else {
                transcript.offset.saturating_sub(1)
            };

            transcript.scroll_to(offset);
        }
    }

    pub(crate) fn clear_pdf_notice(&mut self, id: &PaperId) {
        let Some(chat) = self.conversations.get_mut(id) else {
            return;
        };

        match chat.notice {
            None | Some(Notice::Cancelled | Notice::Failed(_)) => {}
            Some(_) => chat.notice = None,
        }
    }

    pub(crate) fn finish_text_loading(&mut self, document: &PdfDocument) -> bool {
        let Some(chat) = self.conversation_mut() else {
            return false;
        };

        if !matches!(
            chat.notice,
            Some(Notice::LoadingText | Notice::RetryingText)
        ) {
            return false;
        }

        chat.notice = Some(match document.text_state() {
            TextState::Loading => return false,
            TextState::Replaced => Notice::PdfReplaced,
            TextState::Failed => Notice::TextFailed,
            TextState::Ready(pages) if pages.iter().any(|page| !page.trim().is_empty()) => {
                Notice::TextReady
            }
            TextState::Ready(_) => Notice::NoEvidence,
        });
        true
    }

    pub(crate) fn explain(&mut self, paper: ChatPaper<'_>) {
        self.select_paper(Some(paper.id()));
        self.request(paper, RequestKind::Explain);
    }

    pub(crate) fn change_level(&mut self, next: bool) {
        let default_level = self.default_level;
        self.edit(|chat| chat.cycle_level(next, default_level));
    }

    fn request(&mut self, paper: ChatPaper<'_>, kind: RequestKind) {
        if self.is_pending() {
            return;
        }

        let allows_history = match &self.transport {
            Some(transport) => transport.allows_history(),
            None => match &self.providers.profile {
                Ok(profile) if profile.provider == Provider::Codex => {
                    self.providers.backends.codex.allows_history()
                }
                _ => true,
            },
        };

        let default_level = self.default_level;
        let Some(conversation) = self.conversation_mut() else {
            return;
        };
        conversation.level_changed = None;

        let draft = (kind == RequestKind::Question).then(|| conversation.expanded_question());
        if draft.as_ref().is_some_and(|text| text.trim().is_empty()) {
            return;
        }

        let paper = match paper.request_evidence() {
            Ok(paper) => paper,
            Err(notice) => {
                conversation.notice = Some(notice);
                return;
            }
        };

        if kind == RequestKind::Explain && !page_has_text(paper.pages, paper.current_page) {
            conversation.notice = Some(if paper.pages.iter().any(|page| !page.trim().is_empty()) {
                Notice::PageWithoutText(paper.current_page)
            } else {
                Notice::NoEvidence
            });
            return;
        }

        let level = conversation.selected_level.unwrap_or(default_level);
        let question;
        let action = match draft {
            Some(text) => {
                question = text;
                Action::Question(&question)
            }
            None => {
                question = format!("Explain PDF p. {} ({})", paper.current_page, level.label());
                Action::Explain
            }
        };

        conversation.notice = None;
        let history = if allows_history {
            &conversation.turns[conversation.history_start..]
        } else {
            &[]
        };
        let Some(prompt) = build_prompt(paper, level, action, history) else {
            conversation.notice = Some(Notice::NoEvidence);
            return;
        };

        self.clear_usage();
        let result = self.start(paper.id, kind, question, prompt);
        let conversation = self.conversation_mut().expect("request has a conversation");

        match result {
            Ok(()) => conversation.transcript.get_mut().follow(),
            Err(error) => {
                conversation.notice = Some(Notice::Failed(error));
                self.reply_updates.push(ReplyUpdate::Failed {
                    paper_id: paper.id.clone(),
                    error,
                });
            }
        }
    }

    fn start(
        &mut self,
        paper_id: &PaperId,
        kind: RequestKind,
        question: String,
        prompt: AssistantPrompt,
    ) -> Result<(), AssistantError> {
        let provider = self
            .providers
            .profile
            .as_ref()
            .map_or(Provider::Disconnected, |profile| profile.provider);
        if provider == Provider::Codex {
            prompt.check_codex_size()?;
        }

        let supplied_page_count = prompt.supplied_pages.len();
        let reply = self.start_answer(ready(Ok(prompt)), None)?;
        let submitted = (kind == RequestKind::Question).then(|| {
            self.conversations
                .get_mut(paper_id)
                .expect("request has a conversation")
                .take_draft()
        });

        self.pending.insert(
            paper_id.clone(),
            PendingReply {
                submitted,
                show_usage: true,
                paper_id: paper_id.clone(),
                provider,
                question,
                supplied_page_count,
                reply,
            },
        );

        Ok(())
    }

    pub(super) fn start_findings(
        &mut self,
        prepare: impl Future<Output = Result<AssistantPrompt, AssistantError>> + Send + 'static,
    ) -> Result<AnswerJob, AssistantError> {
        let cache = self
            .findings_cache
            .get_or_insert_with(|| Arc::new(Mutex::new(LruCache::new(MAX_CACHED_FINDINGS))));
        let cache = Arc::clone(cache);

        self.start_answer(prepare, Some(cache))
    }

    fn start_answer(
        &mut self,
        prepare: impl Future<Output = Result<AssistantPrompt, AssistantError>> + Send + 'static,
        findings_cache: Option<FindingsCache>,
    ) -> Result<AnswerJob, AssistantError> {
        let started_at = Instant::now();
        self.ensure_runtime()?;

        let runtime = self
            .runtime
            .as_ref()
            .expect("request runtime was initialized");
        let transport = self.transport.clone();
        let backends = self.providers.backends.clone();
        let profile = self.providers.profile.clone();
        let path = self.providers.path.clone();
        let (sender, result) = oneshot::channel();
        let (progress, streaming) = AnswerProgress::channel();
        let usage = progress.usage.subscribe();

        let job = runtime.spawn(async move {
            let reply = async {
                let prompt = prepare.await?;

                if let Some(cache) = &findings_cache
                    && let Some(reply) = cache.lock().unwrap().get(&prompt.input).cloned()
                {
                    check_profile(path.as_deref(), &profile?)?;
                    return Ok(CompletedAnswer {
                        usage: Usage::default(),
                        rendered: reply,
                        cache_entry: None,
                    });
                }

                let answer = match transport {
                    Some(transport) => transport.answer_streaming(&prompt, progress).await,
                    None => {
                        backends
                            .answer(profile.clone()?, &prompt, path.clone(), progress)
                            .await
                    }
                }?;

                let rendered = render_answer(answer, &prompt.supplied_pages, prompt.kind)?;

                // Another window may have replaced the saved login during generation.
                let usage = match profile {
                    Ok(profile)
                        if findings_cache.is_none()
                            && profile.provider != Provider::Disconnected
                            && check_profile(path.as_deref(), &profile).is_ok() =>
                    {
                        *usage.borrow()
                    }
                    _ => Usage::default(),
                };

                Ok(CompletedAnswer {
                    usage,
                    rendered,
                    cache_entry: findings_cache.map(|cache| (cache, prompt.input)),
                })
            }
            .await;
            let _ = sender.send(reply);
        });

        Ok(AnswerJob {
            usage: Usage::default(),
            job,
            result,
            streaming: Some(streaming),
            markdown: String::new(),
            started_at,
            elapsed: Duration::ZERO,
            thinking: true,
        })
    }

    fn ensure_runtime(&mut self) -> Result<(), AssistantError> {
        if self.runtime.is_none() {
            self.runtime = Some(
                Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()
                    .map_err(|_| AssistantError::Unavailable)?,
            );
        }

        Ok(())
    }

    pub(super) fn conversation_mut(&mut self) -> Option<&mut Conversation> {
        let id = self.active_paper.as_ref()?;

        self.conversations.get_mut(id)
    }
}

#[derive(Default)]
pub(super) struct Conversation {
    pub selected_level: Option<ExplanationLevel>,
    pub level_changed: Option<Instant>,
    pub draft: String,
    pastes: Vec<draft::Paste>,
    pub draft_width: Cell<u16>,
    preferred_column: Option<u16>,
    pub caret: usize,
    pub draft_scroll: RefCell<ListScroll>,
    pub transcript: RefCell<Transcript>,
    turns: Vec<Turn>,
    history_start: usize,
    notice: Option<Notice>,
}

impl Conversation {
    fn cycle_level(&mut self, next: bool, default_level: ExplanationLevel) {
        let current = self.selected_level.unwrap_or(default_level);
        self.set_level(Some(current.step(next)));
    }

    fn set_level(&mut self, level: Option<ExplanationLevel>) {
        self.selected_level = level;
        self.level_changed = Some(Instant::now());
    }
}

#[derive(Clone, Copy)]
pub(super) enum Notice {
    Cancelled,
    Failed(AssistantError),
    LoadingText,
    RetryingText,
    TextFailed,
    PdfReplaced,
    TextReady,
    NoEvidence,
    PageWithoutText(usize),
}

impl fmt::Display for Notice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str("Request cancelled."),
            Self::Failed(error) => error.fmt(formatter),
            Self::LoadingText => formatter.write_str("PDF text is loading. Try again shortly."),
            Self::RetryingText => formatter.write_str("Retrying PDF text extraction."),
            Self::PdfReplaced => formatter.write_str("PDF changed. Reopen this paper."),
            Self::TextFailed => formatter.write_str("PDF text extraction failed. Try again."),
            Self::TextReady => formatter.write_str("PDF text ready. Try again."),
            Self::NoEvidence => {
                formatter.write_str("Evidence limit. This PDF has no extractable text.")
            }
            Self::PageWithoutText(page) => {
                write!(
                    formatter,
                    "Evidence limit. PDF page {page} has no extractable text."
                )
            }
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum RequestKind {
    Explain,
    Question,
}

pub(super) struct PendingReply {
    submitted: Option<draft::SubmittedDraft>,
    show_usage: bool,
    paper_id: PaperId,
    pub(super) provider: Provider,
    question: String,
    pub(super) supplied_page_count: usize,
    pub(super) reply: AnswerJob,
}

impl PendingReply {
    fn restore_draft(&mut self, conversation: &mut Conversation) {
        if let Some(submitted) = self.submitted.take() {
            conversation.restore_draft(submitted);
        }
    }
}

type RenderedAnswer = (String, Vec<usize>);

struct CompletedAnswer {
    usage: Usage,
    rendered: RenderedAnswer,
    cache_entry: Option<(FindingsCache, String)>,
}

pub(super) struct AnswerJob {
    usage: Usage,
    job: JoinHandle<()>,
    result: Receiver<Result<CompletedAnswer, AssistantError>>,
    streaming: Option<watch::Receiver<String>>,
    markdown: String,
    started_at: Instant,
    elapsed: Duration,
    thinking: bool,
}

impl AnswerJob {
    pub(super) fn preview(&self) -> Option<&str> {
        (!self.markdown.is_empty()).then_some(self.markdown.as_str())
    }

    pub(super) fn thinking_step(&self) -> Option<u128> {
        self.thinking
            .then(|| self.elapsed.as_millis() / loading::FRAME_INTERVAL.as_millis())
    }

    pub(super) fn elapsed_seconds(&self) -> u64 {
        self.elapsed.as_secs()
    }

    pub(super) fn advance_progress(&mut self, now: Instant) -> bool {
        let previous_step = self.thinking_step();
        let previous_seconds = self.elapsed_seconds();

        self.elapsed = now.saturating_duration_since(self.started_at);

        previous_step != self.thinking_step() || previous_seconds != self.elapsed_seconds()
    }

    pub(super) fn poll_result(&mut self) -> Option<Result<RenderedAnswer, AssistantError>> {
        let completed = match self.result.try_recv() {
            Ok(Ok(completed)) => completed,
            Ok(Err(error)) => return Some(Err(error)),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Closed) => return Some(Err(AssistantError::Unavailable)),
        };

        // Stop or a selection change can discard a finished job before the UI polls it.
        if let Some((cache, input)) = completed.cache_entry {
            cache.lock().unwrap().put(input, completed.rendered.clone());
        }

        self.usage = completed.usage;
        Some(Ok(completed.rendered))
    }

    pub(super) fn poll_preview(&mut self) -> Option<(&str, bool)> {
        let streaming = self.streaming.as_mut()?;
        let changed = streaming.has_changed();
        if matches!(changed, Ok(false)) {
            return None;
        }

        let markdown = preview_markdown(&streaming.borrow_and_update());
        if changed.is_err() {
            // A closed watch channel can still contain one unread snapshot.
            self.streaming = None;
        }

        if markdown == self.markdown {
            return None;
        }

        // A provider can replace its preview. Once readable text appeared, keep streaming.
        if self.thinking && partial_reply_has_body(&markdown) {
            self.thinking = false;
        }
        let added_text = !markdown.trim().is_empty() && markdown.trim() != self.markdown.trim();
        self.markdown = markdown;
        Some((&self.markdown, added_text))
    }
}

impl Drop for AnswerJob {
    fn drop(&mut self) {
        // Each request owns its receiver. Cancelled work can never deliver to its replacement.
        self.job.abort();
    }
}

#[cfg(test)]
#[path = "provider_login_tests.rs"]
mod provider_login_tests;

mod draft;
mod saved_chat;
