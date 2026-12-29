// Adapted from Texo 0.4.0 chat_view.rs and chat_transcript.rs. See LICENSE.

mod composer;
pub(super) mod crow;
mod history;
pub(super) mod selection;
mod viewport;

use std::borrow::Cow;

use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Constraint, Layout, Margin, Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::markdown::{self, SoftWraps, wrap_text};
use crate::theme;
use selection::VisibleText;

pub(super) use self::composer::DraftRows;
pub(super) use self::viewport::Transcript;
use super::citations::{self, Link};
use super::prompt::{ExplanationLevel, Turn};
use super::provider::has_inline_pdf_citation;
use super::session::{AnswerJob, Conversation, Notice, PendingReply};
use super::usage::{Usage, UsageLabel};
use super::{Assistant, Provider};

const CONTINUATION: &str = "   ";
const MIN_COMPOSER_ROWS: u16 = 1;
const HEADING_ROWS: u16 = 1;
const HEADING_AND_STATUS_ROWS: u16 = 2;
const HEADER_GAP_ROWS: u16 = 1;
const COMPOSER_GAP_ROWS: u16 = 1;
const MIN_TRANSCRIPT_ROWS: u16 = MIN_HISTORY_ROWS + COMPOSER_GAP_ROWS;
const MIN_TRANSCRIPT_WITH_HEADING_ROWS: u16 = HEADING_ROWS + HEADER_GAP_ROWS + MIN_TRANSCRIPT_ROWS;
const INPUT_VERTICAL_PADDING: u16 = 1;
const MIN_SPARE_ROWS_FOR_HEADER_GAP: u16 = 11;
const MIN_PADDED_COMPOSER_WIDTH: u16 = 24;
const WIDE_STATUS_WIDTH: u16 = 38;
const HISTORY_ROWS_BEFORE_PADDING: u16 = 6;
const PADDED_INPUT_SPARE_ROWS: u16 = HISTORY_ROWS_BEFORE_PADDING + INPUT_VERTICAL_PADDING * 2;
const MIN_HISTORY_ROWS: u16 = 1;
const CHAT_TAB_SPACES: &str = "    ";
// Reserve a separator, an answer heading, its blank line, and the first body row.
const REPLY_PREVIEW_ROWS: usize = 4;
const SEPARATOR_AND_FIRST_LINE: usize = 2;
const EVIDENCE_LIMIT_HEADING: &str = "Evidence limit";
const THINKING_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

impl Assistant {
    pub fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        current_page: Option<usize>,
        focused: bool,
        _accent: Color,
        _muted: Color,
    ) {
        self.draw_themed(frame, area, current_page, focused, theme::ThemeName::Texo);
    }

    pub(crate) fn draw_themed(
        &self,
        frame: &mut Frame,
        area: Rect,
        current_page: Option<usize>,
        focused: bool,
        theme: theme::ThemeName,
    ) {
        if area.is_empty() {
            self.selection.take();
            self.citations.borrow_mut().hide();
            if let Some(chat) = self.conversation() {
                chat.transcript.borrow_mut().hide_controls();
            }
            return;
        }

        frame.render_widget(Block::default().style(theme::text()), area);
        let inner = theme::paper_side_content(area);
        let (Some(conversation), Some(_)) = (self.conversation(), current_page) else {
            self.selection.take();
            self.citations.borrow_mut().hide();
            let message_area = Rect::new(
                inner.x,
                inner.y + 1,
                inner.width,
                inner.height.saturating_sub(1),
            );
            frame.render_widget(
                Paragraph::new("No paper open").style(theme::muted()),
                message_area,
            );
            return;
        };

        let feedback = self.feedback(inner.width);
        let feedback_height = self.feedback_height(inner, &feedback);
        let has_transcript = !self.turns().is_empty() || self.is_pending();
        let layout = ChatLayout::new(inner, feedback_height, conversation, has_transcript);

        let mut visible = VisibleText::default();
        if has_transcript {
            let mut citations = self.citations.borrow_mut();
            visible = draw_transcript(
                frame,
                layout.history,
                conversation,
                self.turns(),
                self.pending_question()
                    .map(|question| (question, self.pending_answer())),
                layout.compact,
                &mut citations,
            );

            let mut transcript = conversation.transcript.borrow_mut();
            if self.command_suggestions_open() {
                transcript.hide_controls();
            } else {
                // Use the pane inset for the track when available. The shaded
                // question keeps its full width, including both padding rows.
                let mut track = layout.history;
                if !track.is_empty() && track.right() < area.right() {
                    track.width += 1;
                }
                transcript.draw_controls(frame, track, layout.gap, focused);
            }

            if focused {
                citations.paint_focus(frame);
            }
        } else {
            conversation.transcript.take();
            self.citations.borrow_mut().hide();

            if !(focused && self.command_suggestions_open()) {
                self.crow.draw(frame, layout.history);
            }
        }

        frame.render_widget(feedback, layout.feedback);
        if !self.is_pending()
            && let Some(notice) = self.notice()
        {
            let marker = notice_style(notice).0;
            visible.notice(
                frame,
                layout.feedback,
                &notice.to_string(),
                marker.cell_width(),
            );
        }

        if focused && self.command_suggestions_open() {
            visible = VisibleText::default();
        }
        layout.draft.map_selection(
            &mut visible,
            layout.input,
            layout.padding,
            conversation.draft_width.get(),
        );

        let composer = Block::default().style(Style::new().bg(theme::ELEVATED));
        frame.render_widget(composer, layout.input);

        layout.draft.draw(
            frame,
            layout.input,
            layout.padding,
            conversation,
            focused && !self.citations.borrow().has_focus(),
            (!self.selection.borrow().selecting()).then_some(theme),
        );
        self.selection.borrow_mut().update(frame, visible);
        if !layout.status.is_empty() {
            draw_chat_status(
                frame,
                inner,
                self.model_label(),
                self.status_level(),
                self.usage,
            );
        }

        if focused && !self.is_pending() {
            let menu = layout.history.union(layout.feedback);
            self.suggestions
                .draw(frame, menu, &conversation.draft, layout.padding);
        }
    }

    fn editable_layout(&self, area: Rect) -> Option<ChatLayout<'_>> {
        let inner = theme::paper_side_content(area);
        let feedback = self.feedback(inner.width);
        let feedback_height = self.feedback_height(inner, &feedback);
        let has_transcript = !self.turns().is_empty() || self.is_pending();

        Some(ChatLayout::new(
            inner,
            feedback_height,
            self.conversation()?,
            has_transcript,
        ))
    }

    pub(crate) fn remove_pdf_quote(&mut self, area: Rect, point: Position) -> bool {
        let Some(layout) = self.editable_layout(area) else {
            return false;
        };
        let Some(byte) = layout.draft.glyph_at(layout.input, layout.padding, point) else {
            return false;
        };

        self.conversation_mut()
            .is_some_and(|chat| chat.remove_quote_at(byte))
    }

    pub(crate) fn place_draft_caret(&mut self, area: Rect, point: Position) {
        if let Some(layout) = self.editable_layout(area)
            && let Some(byte) = layout.draft.byte_at(layout.input, layout.padding, point)
            && let Some(chat) = self.conversation_mut()
        {
            chat.snap_caret(byte);
        }
    }

    pub(crate) fn feedback_fits(&self, area: Rect) -> bool {
        let inner = theme::paper_side_content(area);
        line_count(&self.feedback(inner.width), inner.width) <= feedback_capacity(inner)
    }

    pub(crate) fn heading_fits(&self, inner: Rect) -> bool {
        let feedback = self.feedback(inner.width);
        let has_transcript = !self.turns().is_empty() || self.is_pending();
        heading_fits(
            inner,
            self.feedback_height(inner, &feedback),
            has_transcript,
        )
    }

    fn feedback_height(&self, inner: Rect, feedback: &Paragraph<'_>) -> u16 {
        let mut rows = line_count(feedback, inner.width);

        // Normally suggestions overlay history. If no history fits, reserve a
        // selection row before allocating space to the heading and status.
        if inner.height <= MIN_COMPOSER_ROWS + HEADING_AND_STATUS_ROWS
            && let Some(chat) = self.conversation()
            && self.suggestions.open(&chat.draft)
        {
            rows = rows.max(1);
        }

        rows.min(feedback_capacity(inner))
    }

    fn feedback(&self, width: u16) -> Paragraph<'static> {
        if let Some(reply) = self.pending_reply() {
            let width = usize::from(width);
            let label = Line::styled(reply.activity_label(width), theme::muted());
            return Paragraph::new(label);
        }

        let Some(notice) = self.notice() else {
            return Paragraph::default();
        };
        let (marker, style) = notice_style(notice);
        wrapped(format!("{marker}{notice}")).style(style)
    }
}

fn notice_style(notice: Notice) -> (&'static str, Style) {
    match notice {
        Notice::Failed(_) | Notice::TextFailed | Notice::PdfReplaced => {
            ("! ", Style::new().fg(theme::ERROR))
        }
        Notice::Cancelled => ("– ", theme::muted()),
        Notice::LoadingText
        | Notice::RetryingText
        | Notice::TextReady
        | Notice::NoEvidence
        | Notice::PageWithoutText(_) => ("", theme::muted()),
    }
}

struct ChatLayout<'a> {
    history: Rect,
    feedback: Rect,
    gap: Rect,
    input: Rect,
    status: Rect,
    padding: u16,
    compact: bool,
    draft: DraftRows<'a>,
}

impl<'a> ChatLayout<'a> {
    fn new(
        inner: Rect,
        feedback_height: u16,
        conversation: &'a Conversation,
        has_transcript: bool,
    ) -> Self {
        let remaining = inner
            .height
            .saturating_sub(feedback_height + MIN_COMPOSER_ROWS);
        let heading_height = u16::from(heading_fits(inner, feedback_height, has_transcript));
        let omit_status = has_transcript
            && (MIN_TRANSCRIPT_ROWS..=MIN_TRANSCRIPT_WITH_HEADING_ROWS).contains(&remaining);
        let status_height = u16::from(remaining > 0 && !omit_status);
        let spare_rows = remaining.saturating_sub(heading_height + status_height);
        let composer_gap = if has_transcript && spare_rows >= MIN_TRANSCRIPT_ROWS {
            COMPOSER_GAP_ROWS
        } else {
            0
        };

        // The two gaps are already spoken for. On short screens give those
        // rows to the answer before adding padding to both prompt and draft.
        let transcript_gap = if has_transcript && heading_height > 0 {
            HEADER_GAP_ROWS
        } else {
            0
        };
        let space_for_padding = spare_rows.saturating_sub(transcript_gap + composer_gap);
        let padding = if inner.width >= MIN_PADDED_COMPOSER_WIDTH
            && space_for_padding >= PADDED_INPUT_SPARE_ROWS
        {
            INPUT_VERTICAL_PADDING
        } else {
            0
        };

        let header_gap = if heading_height > 0
            && (has_transcript || (padding > 0 && spare_rows >= MIN_SPARE_ROWS_FOR_HEADER_GAP))
        {
            HEADER_GAP_ROWS
        } else {
            0
        };

        let composer_spare_rows = spare_rows.saturating_sub(header_gap + composer_gap);
        let extra_rows = composer_spare_rows.saturating_sub(MIN_HISTORY_ROWS + padding * 2);
        let capacity = MIN_COMPOSER_ROWS + extra_rows;

        let width = composer::input_block(padding).inner(inner).width;
        let mut draft = DraftRows::new(&conversation.draft, conversation.caret, width);

        // In a padded composer the scrollbar already has a column of its own.
        let needs_track = padding == 0 && width > 1 && draft.height() > usize::from(capacity);
        let width = width - u16::from(needs_track);
        if needs_track {
            draft = DraftRows::new(&conversation.draft, conversation.caret, width);
        }
        conversation.draft_width.set(width);

        let composer_rows = draft.height().min(usize::from(capacity)) as u16;

        let [_, _, history, feedback_area, gap, input, status] = Layout::vertical([
            Constraint::Length(heading_height),
            Constraint::Length(header_gap),
            Constraint::Fill(1),
            Constraint::Length(feedback_height),
            Constraint::Length(composer_gap),
            Constraint::Length(composer_rows + padding * 2),
            Constraint::Length(status_height),
        ])
        .areas(inner);

        let content = composer::input_block(padding).inner(input);
        draft.fit_viewport(content.height, &conversation.draft_scroll.borrow());

        Self {
            history,
            feedback: feedback_area,
            gap,
            input,
            status,
            padding,
            compact: padding == 0,
            draft,
        }
    }
}

pub(super) fn draw_chat_status(
    frame: &mut Frame,
    chat: Rect,
    model: &str,
    selected_level: Option<ExplanationLevel>,
    usage: Usage,
) {
    // Anchor the label independently of the draft height, including while the picker is open.
    let Some(row) = chat.rows().next_back() else {
        return;
    };

    let empty_input_height = HEADING_AND_STATUS_ROWS + MIN_COMPOSER_ROWS + PADDED_INPUT_SPARE_ROWS;
    let padded = chat.width >= WIDE_STATUS_WIDTH
        || (chat.width >= MIN_PADDED_COMPOSER_WIDTH && chat.height >= empty_input_height);
    let area = row.inner(Margin::new(u16::from(padded), 0));
    let available = area.width.saturating_sub(model.cell_width());
    let level = selected_level.map(|level| status_level_label(level, available));
    let level_width = level.map_or(0, |text| text.cell_width() + 1);
    let area = draw_usage(frame, area, model.cell_width() + level_width, usage);

    let model_area = if let Some(level_text) = level {
        let label = Line::styled(format!(" {level_text}"), theme::muted());

        let [model_area, level_area] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(label.width() as u16),
        ])
        .areas(area);

        frame.render_widget(label, level_area);
        model_area
    } else {
        area
    };

    // Drop the provider prefix before clipping the model version.
    let model = if model.cell_width() > model_area.width {
        model.strip_prefix("Claude ").unwrap_or(model)
    } else {
        model
    };

    // Align with the draft when possible, yielding the indent before clipping a name.
    let draft_indent = composer::PROMPT.cell_width();
    let indent = draft_indent.min(model_area.width.saturating_sub(model.cell_width()));
    let label = Line::from(vec![
        Span::raw(" ".repeat(usize::from(indent))),
        Span::raw(model),
    ]);
    frame.render_widget(label.style(theme::text()), model_area);
}

fn draw_usage(frame: &mut Frame, area: Rect, reserved: u16, usage: Usage) -> Rect {
    let Some(label) = usage.label(std::time::SystemTime::now()) else {
        return area;
    };

    let (text, color) = match label {
        UsageLabel::Limit(text) => (text, theme::LAVENDER),
        UsageLabel::Tokens(text) => (text, theme::GREEN),
    };
    let width = text.cell_width();
    const USAGE_GAP: u16 = 2;
    if reserved + composer::PROMPT.cell_width() + USAGE_GAP + width > area.width {
        return area;
    }

    let mut remaining = area;
    remaining.width -= width + USAGE_GAP;
    frame.render_widget(
        Line::styled(text, theme::text().fg(color)).right_aligned(),
        area,
    );
    remaining
}

fn status_level_label(level: ExplanationLevel, available: u16) -> &'static str {
    // Leave one cell between the model and the level.
    if level.label().cell_width() < available {
        return level.label();
    }

    match level {
        ExplanationLevel::Beginner => "Beg.",
        ExplanationLevel::Novice => "Nov.",
        ExplanationLevel::Intermediate => "Int.",
        ExplanationLevel::Advanced => "Adv.",
        ExplanationLevel::Expert => "Exp.",
    }
}

fn feedback_capacity(area: Rect) -> u16 {
    area.height.saturating_sub(MIN_COMPOSER_ROWS)
}

fn heading_fits(area: Rect, feedback_height: u16, has_transcript: bool) -> bool {
    let content_rows = if has_transcript {
        MIN_TRANSCRIPT_WITH_HEADING_ROWS
    } else {
        HEADING_AND_STATUS_ROWS
    };
    area.height >= feedback_height.saturating_add(MIN_COMPOSER_ROWS + content_rows)
}

fn draw_transcript(
    frame: &mut Frame,
    area: Rect,
    conversation: &Conversation,
    turns: &[Turn],
    pending: Option<(&str, Option<&str>)>,
    compact: bool,
    citations: &mut citations::Citations,
) -> VisibleText {
    let mut visible = VisibleText::default();
    if area.is_empty() || (turns.is_empty() && pending.is_none()) {
        citations.hide();
        return visible;
    }

    let width = usize::from(area.width)
        .saturating_sub(CONTINUATION.len() + 1)
        .max(1);
    let mut transcript = conversation.transcript.borrow_mut();
    let mut history = transcript
        .history
        .take()
        .filter(|history| history.matches(turns, width, compact))
        .unwrap_or_else(|| history::History::new(turns, width, compact));
    let completed_rows = history.rows.len();
    if let Some((question, preview)) = pending {
        history.append_pending(question, preview);
    }

    let saved_history_start = history.opening_offset(area.height);
    let requested = transcript.layout(
        &history.rows,
        &history.wraps,
        area.height,
        saved_history_start,
    );

    // The transcript already reserves the rightmost cell when wrapping.
    let mut content = area;
    if transcript.bottom > 0 && content.width > 1 {
        content.width -= 1;
    }

    let (offset, first_visible) =
        citations.update(history.links.clone(), content, requested, &history.rows);
    transcript.apply_layout(requested, offset);

    for (row, (index, line)) in
        (area.top()..area.bottom()).zip(history.rows.iter().enumerate().skip(first_visible))
    {
        let row_area = Rect::new(area.x, row, area.width, 1);
        frame.buffer_mut().set_style(row_area, line.style);
        frame.render_widget(line, row_area);
        let text_area = Rect::new(content.x, row, content.width, 1);
        visible.transcript_row(text_area, line, history.wraps.get(&index));
    }

    if pending.is_some() {
        history.discard_pending(completed_rows);
    }
    transcript.history = Some(history);
    visible
}

enum Reply<'a> {
    Complete(&'a Turn),
    Partial(&'a str),
}

impl PendingReply {
    pub(super) fn activity_label(&self, width: usize) -> String {
        let elapsed = format!("{}s", self.reply.elapsed_seconds());
        let status = match self.reply.thinking_step() {
            Some(step) => {
                let spinner = thinking_frame(step);
                let label = match self.provider {
                    Provider::Codex => "Waiting for Codex",
                    Provider::OpenAi => "Waiting for OpenAI",
                    Provider::Anthropic => "Waiting for Claude",
                    Provider::Gemini => "Waiting for Gemini",
                    Provider::Copilot => "Waiting for GitHub Copilot",
                    Provider::DeepSeek => "Waiting for DeepSeek",
                    Provider::Ollama => "Waiting for Ollama",
                    Provider::Disconnected => "Waiting",
                };

                let waiting = format!("{spinner} {label} {elapsed}");
                if Line::from(waiting.as_str()).width() <= width {
                    waiting
                } else {
                    format!("{spinner} Waiting {elapsed}")
                }
            }
            None => format!("  Writing {elapsed}"),
        };

        if Line::from(status.as_str()).width() > width {
            return elapsed;
        }

        let count = self.supplied_page_count;
        let unit = if count == 1 { "excerpt" } else { "excerpts" };
        let detail = format!("{status}  {count} {unit}");

        if Line::from(detail.as_str()).width() <= width {
            return detail;
        }

        status
    }
}

impl AnswerJob {
    pub(super) fn progress_label(&self, width: usize) -> String {
        let seconds = self.elapsed_seconds();
        let spinner = self.thinking_step().map_or(" ", thinking_frame);
        let label = format!("{spinner} Working ({seconds}s)");

        if Line::from(label.as_str()).width() <= width {
            return label;
        }

        format!("{seconds}s")
    }
}

fn thinking_frame(step: u128) -> &'static str {
    let frame = (step % THINKING_FRAMES.len() as u128) as usize;

    THINKING_FRAMES[frame]
}

pub(super) fn findings_rows(
    text: &str,
    cited_pages: Option<&[usize]>,
    width: usize,
) -> Vec<Line<'static>> {
    match cited_pages {
        Some(pages) => completed_answer_rows(
            text,
            pages,
            width,
            AnswerView::Findings,
            &mut Vec::new(),
            &mut SoftWraps::default(),
        ),
        None => {
            let markdown = markdown::Markdown::parse_partial(text, width);
            protect_citation_text(text, markdown).rows(width)
        }
    }
}

pub(super) fn partial_reply_has_body(source: &str) -> bool {
    // A one-cell width checks for body text without fitting it to a particular pane.
    let markdown = markdown::Markdown::parse_partial(source, 1);
    let markdown = protect_citation_text(source, markdown);

    markdown
        .text
        .graphemes(true)
        .any(|grapheme| !grapheme.trim().is_empty() && grapheme.cell_width() > 0)
}

fn append_reply_rows(
    rows: &mut Vec<Line<'static>>,
    wraps: &mut SoftWraps,
    links: &mut Vec<Link>,
    reply: Reply<'_>,
    width: usize,
) {
    let first_link = links.len();
    let mut answer_wraps = SoftWraps::default();
    let answer = layout_reply(reply, width, links, &mut answer_wraps);
    if answer.is_empty() {
        return;
    }

    rows.push(Line::default());
    for (index, wrap) in answer_wraps {
        wraps.insert(rows.len() + index, wrap);
    }
    for link in &mut links[first_link..] {
        link.place_in_transcript(rows.len(), CONTINUATION.len());
    }

    let reply_marker = Span::styled(" • ", Style::new().fg(theme::PRIMARY_ACTION));
    rows.extend(with_marker(answer, reply_marker, theme::text()));
}

fn append_prompt(
    rows: &mut Vec<Line<'static>>,
    wraps: &mut SoftWraps,
    question: &str,
    width: usize,
    compact: bool,
) {
    let prompt_style = theme::text().bg(theme::ELEVATED);

    if !compact {
        rows.push(Line::styled("", prompt_style));
    }

    let question = display_question_text(question);
    let ranges = markdown::wrapped_ranges(&question, width, &[], false);
    for (index, pair) in ranges.windows(2).enumerate() {
        let gap = &question[pair[0].end..pair[1].start];
        if !gap.contains('\n') {
            let wrap = markdown::Continuation {
                gap: gap.to_owned(),
                indent: 0,
            };
            wraps.insert(rows.len() + index + 1, wrap);
        }
    }

    let wrapped = ranges
        .into_iter()
        .map(|range| Line::raw(question[range].to_owned()))
        .collect();
    let marker = if compact {
        Span::styled(composer::PROMPT, theme::focus_rail(true))
    } else {
        Span::styled(format!(" {}", composer::PROMPT), theme::focus_rail(true))
    };

    rows.extend(with_marker(wrapped, marker, prompt_style));

    if !compact {
        rows.push(Line::styled("", prompt_style));
    }
}

fn with_marker<'a>(
    rows: Vec<Line<'a>>,
    first_marker: Span<'a>,
    style: Style,
) -> impl Iterator<Item = Line<'a>> {
    rows.into_iter().enumerate().map(move |(index, mut line)| {
        let marker = if index == 0 {
            first_marker.clone()
        } else {
            Span::raw(&CONTINUATION[..first_marker.width()])
        };
        line.spans.insert(0, marker);
        line.style(style)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnswerView {
    Chat,
    Findings,
}

fn layout_reply(
    reply: Reply<'_>,
    width: usize,
    links: &mut Vec<Link>,
    wraps: &mut SoftWraps,
) -> Vec<Line<'static>> {
    match reply {
        Reply::Complete(turn) => completed_answer_rows(
            &turn.answer,
            &turn.cited_pages,
            width,
            AnswerView::Chat,
            links,
            wraps,
        ),
        Reply::Partial(source) => {
            let markdown = markdown::Markdown::parse_chat(source, width);
            let mut rows = Vec::new();
            protect_chat_text(source, markdown).append_chat_rows(width, &mut rows, wraps);
            rows
        }
    }
}

fn completed_answer_rows(
    source: &str,
    cited_pages: &[usize],
    width: usize,
    view: AnswerView,
    links: &mut Vec<Link>,
    wraps: &mut SoftWraps,
) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let mut passage_start = 0;
    let mut line_start = 0;
    let mut pending: Option<Vec<std::num::NonZeroUsize>> = None;

    // Find Didakt's validated rows before parsing Markdown. An open fence in a
    // provider passage must never swallow the citation or create a new link.
    for line in source.split_inclusive('\n') {
        let line_end = line_start + line.len();
        let content = line.trim_end_matches('\n');
        if let Some(pages) = citations::validated_pages(content, cited_pages) {
            let passage = source[passage_start..line_start].trim_end_matches('\n');
            let placement = citations::placement(passage);
            if let Some(previous) = pending.take()
                && (previous != pages || !placement.continues_section)
            {
                citations::append_links(&mut rows, links, &previous, width, false);
            }

            append_completed_markdown(&mut rows, passage, width, view, wraps);
            if view == AnswerView::Findings {
                let style = Style::new().fg(theme::REFERENCE_TEXT);
                rows.extend(styled_plain_rows(content, width, style));
            } else if placement.inline {
                citations::append_links(&mut rows, links, &pages, width, true);
            } else {
                pending = Some(pages);
            }

            passage_start = line_end;
        }

        line_start = line_end;
    }

    if let Some(pages) = pending {
        citations::append_links(&mut rows, links, &pages, width, false);
    }

    append_answer_tail(&mut rows, &source[passage_start..], width, view, wraps);
    rows
}

fn append_answer_tail(
    rows: &mut Vec<Line<'static>>,
    tail: &str,
    width: usize,
    view: AnswerView,
    wraps: &mut SoftWraps,
) {
    let body = tail
        .trim_start_matches('\n')
        .strip_prefix(EVIDENCE_LIMIT_HEADING)
        .and_then(|rest| rest.strip_prefix('\n'));
    let Some(body) = body else {
        append_completed_markdown(rows, tail, width, view, wraps);
        return;
    };

    if !rows.is_empty() {
        rows.push(Line::default());
    }

    let style = theme::muted().add_modifier(Modifier::BOLD);
    rows.extend(styled_plain_rows(EVIDENCE_LIMIT_HEADING, width, style));
    if view == AnswerView::Chat {
        rows.push(Line::default());
    }

    append_completed_markdown(rows, body, width, view, wraps);
}

fn styled_plain_rows(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    let span = markdown::StyledText {
        bytes: 0..text.len(),
        style,
    };
    wrap_text(text, width, &[span], &[])
}

fn append_completed_markdown(
    rows: &mut Vec<Line<'static>>,
    source: &str,
    width: usize,
    view: AnswerView,
    wraps: &mut SoftWraps,
) {
    let markdown = match view {
        AnswerView::Chat => markdown::Markdown::parse_chat(source, width),
        AnswerView::Findings => markdown::Markdown::parse(source, width),
    };
    let markdown = match view {
        AnswerView::Chat => protect_chat_text(source, markdown),
        AnswerView::Findings => protect_citation_text(source, markdown),
    };
    if markdown.text.is_empty() {
        return;
    }

    if !rows.is_empty() && source.starts_with('\n') {
        rows.push(Line::default());
    }

    match view {
        AnswerView::Chat => markdown.append_chat_rows(width, rows, wraps),
        AnswerView::Findings => rows.extend(markdown.rows(width)),
    }
}

fn protect_chat_text(source: &str, markdown: markdown::Markdown) -> markdown::Markdown {
    let markdown = protect_citation_text(source, markdown);
    if markdown.text.contains("[p. ") {
        return markdown::Markdown::literal(
            &source.trim_start_matches('\n').replace("[p. ", "［p. "),
        );
    }

    markdown
}

fn protect_citation_text(source: &str, markdown: markdown::Markdown) -> markdown::Markdown {
    // Markdown can decode brackets and remove emphasis around a reserved citation.
    // Fall back to literal source and neutralize raw citation markers in partial text.
    let raw_citation = has_inline_pdf_citation(source);
    if raw_citation || has_inline_pdf_citation(&markdown.text) {
        let source = source.trim_start_matches('\n');
        if raw_citation {
            markdown::Markdown::literal(&source.replace('[', "［"))
        } else {
            markdown::Markdown::literal(source)
        }
    } else {
        markdown
    }
}

fn display_question_text(text: &str) -> Cow<'_, str> {
    if text.contains('\t') {
        Cow::Owned(text.replace('\t', CHAT_TAB_SPACES))
    } else {
        Cow::Borrowed(text)
    }
}

fn wrapped(text: impl Into<ratatui::text::Text<'static>>) -> Paragraph<'static> {
    Paragraph::new(text).wrap(Wrap { trim: true })
}

fn line_count(paragraph: &Paragraph<'_>, width: u16) -> u16 {
    u16::try_from(paragraph.line_count(width)).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests;
