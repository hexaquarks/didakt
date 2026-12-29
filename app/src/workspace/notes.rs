mod gutter;
mod hybrid;
mod preview_selection;
mod selection;
mod vim;
pub(super) use selection::{Body, copy_key};

use std::cell::RefCell;
use std::fs::{self, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};
use ratatui_textarea::{CursorMove, DataCursor, TextArea, WrapMode};
use tempfile::NamedTempFile;

use crate::markdown::{Markdown, PreviewRows};
use crate::paper::{Paper, PaperId};
use crate::paper_notes::{PaperNotes, read_markdown};
use crate::scrollbar::{ListRows, ListScroll, Scroll};
use crate::theme;
use hybrid::{Cursor, Hybrid, LineNumbers, LinkedPaper};

use super::{
    EditorInputMode,
    keybindings::{EDITOR_RECOVERY_HINT, EDITOR_RECOVERY_KEY, NOTES_RETRY_HINT, NOTES_RETRY_KEY},
    notebook_sources::{self, SourceLink},
    view::draw_empty_state,
};

pub(super) const AUTOSAVE_DELAY: Duration = Duration::from_millis(350);
const WRITE_LOCK_FILE: &str = ".notes.lock";
const MAX_ERROR_ROWS: u16 = 3;
pub(super) const MIN_FEEDBACK_ROWS: u16 = 3;

pub(super) fn excerpt_source_label(
    paper: Option<&Paper>,
    link: &SourceLink,
    width: usize,
) -> String {
    if let Some(paper) = paper
        && let Some(label) = LinkedPaper::new(paper, None).label(link, width)
    {
        return label;
    }

    let mut label = link.paper_id().label();
    if let Some(page) = link.page() {
        label.push_str(&format!(", p. {page}"));
    }
    label
}

pub(super) fn display_excerpt(text: &str, paper: Option<&Paper>, width: usize) -> String {
    if !text.contains("didakt://") {
        return text.to_owned();
    }

    let mut excerpt = String::new();
    let mut start = 0;
    for (range, link) in notebook_sources::links(text) {
        excerpt.push_str(&text[start..range.start]);
        excerpt.push_str(&excerpt_source_label(paper, &link, width));
        start = range.end;
    }

    // A truncated excerpt may end in the middle of a destination.
    let tail = &text[start..];
    if tail.ends_with('…')
        && let Some((label, destination)) = tail.rsplit_once("](didakt://")
        && !destination.contains(')')
        && let Some((before, _)) = label.rsplit_once('[')
    {
        excerpt.push_str(before);
        excerpt.push('…');
    } else {
        excerpt.push_str(tail);
    }

    excerpt
}

pub(super) struct NoteExport {
    pub title: String,
    pub text: String,
    pub source: PathBuf,
}

#[derive(Default)]
pub(super) struct Notes {
    pub(super) activity: super::activity::Recorder,
    pub(super) visible: bool,
    store: Option<PaperNotes>,
    draft: Option<Draft>,
}

#[derive(Default)]
pub(super) struct Preview {
    source: String,
    width: u16,
    rows: PreviewRows,
    selection: preview_selection::Selection,
    rows_with_scrollbar: Option<PreviewRows>,
    pub(super) offset: usize,
    scroll_limit: usize,
    height: u16,
    scroll: ListScroll,
    paper: Option<LinkedPaper>,
    follow_link: Option<fn(&str) -> bool>,
    link_hits: Vec<(Rect, String)>,
}

struct Draft {
    activity: super::activity::Recorder,
    store: PaperNotes,
    paper: Paper,
    page_count: Option<usize>,
    editor: io::Result<PaperEditor>,
    save: SaveState,
    nonempty_write: bool,
}

// Several source visits can return to the same note in any order. They share
// one parking place for the draft, even if the most recent tab is closed.
#[derive(Clone, Default)]
pub(super) struct SuspendedDraft(Rc<RefCell<Option<Draft>>>);

impl SuspendedDraft {
    pub(super) fn matches(&self, id: &PaperId) -> bool {
        self.0
            .borrow()
            .as_ref()
            .is_some_and(|draft| &draft.paper.id == id)
    }

    pub(super) fn swap(&self, editor: &mut Notes) {
        std::mem::swap(&mut *self.0.borrow_mut(), &mut editor.draft);
    }
}

struct PaperEditor {
    markdown: MarkdownEditor,
    saved_text: Option<String>,
    conflict: bool,
    quote_blocked: bool,
}

pub(super) struct MarkdownEditor {
    widget: RefCell<TextArea<'static>>,
    hybrid: RefCell<Hybrid>,
    vim: vim::Vim,
    drag: Option<selection::Drag>,
}

pub(super) enum Paste {
    Ignored,
    Search,
    Edited,
}

enum SaveState {
    Clean,
    Saved,
    Pending(Instant),
    Failed(io::Error),
    CopyFailed { conflict: bool },
    Recovered { path: PathBuf, conflict: bool },
}

impl Notes {
    pub(super) fn in_profile(library: &Path) -> Self {
        Self {
            store: Some(PaperNotes::new(library)),
            ..Self::default()
        }
    }

    pub(super) fn with_profile(library: &Path, pdf: &Path) -> Self {
        let mut notes = Self::in_profile(library);
        if let Some(store) = &mut notes.store {
            store.set_transfer_source(pdf);
        }

        notes
    }

    pub(super) fn attach(&mut self, paper: &Paper, page_count: Option<usize>) {
        // An editor opened from the library travels with the note into the reader.
        if let Some(draft) = &mut self.draft
            && draft.paper.id == paper.id
            && draft.page_count.is_none()
            && let Some(count) = page_count
            && let Ok(editor) = &mut draft.editor
        {
            draft.page_count = Some(count);
            editor.markdown.hybrid.get_mut().set_page_count(count);
        }

        if !self.visible || self.draft.is_some() {
            return;
        }
        let Some(store) = &self.store else {
            return;
        };

        self.draft = Some(Draft {
            activity: self.activity.clone(),
            store: store.clone(),
            paper: paper.clone(),
            page_count,
            editor: read_editor(store, paper, page_count),
            save: SaveState::Clean,
            nonempty_write: false,
        });
    }

    pub(super) fn for_tab(&self) -> Self {
        Self {
            activity: self.activity.clone(),
            store: self.store.clone(),
            ..Self::default()
        }
    }

    // Park the draft with its reader while keeping the profile available to the next one.
    pub(super) fn suspend(&mut self) -> Self {
        self.clear_selection();
        Self {
            visible: std::mem::take(&mut self.visible),
            draft: self.draft.take(),
            ..self.for_tab()
        }
    }

    pub(super) fn swap_draft(&mut self, other: &mut Self) {
        std::mem::swap(&mut self.draft, &mut other.draft);
    }

    pub(super) fn draft_id(&self) -> Option<PaperId> {
        self.draft.as_ref().map(|draft| draft.paper.id.clone())
    }

    pub(super) fn detach(&mut self) {
        self.draft = None;
    }

    pub(super) fn editor_loaded(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| draft.editor.is_ok())
    }

    pub(super) fn vim_inserting(&self) -> bool {
        self.draft
            .as_ref()
            .and_then(|draft| draft.editor.as_ref().ok())
            .is_some_and(|editor| editor.markdown.inserting())
    }

    pub(super) fn vim_escape_label(&self) -> Option<&'static str> {
        self.draft
            .as_ref()?
            .editor
            .as_ref()
            .ok()?
            .markdown
            .escape_label()
    }

    pub(super) fn reset_input_mode(&mut self) {
        if let Some(draft) = &mut self.draft
            && let Ok(editor) = &mut draft.editor
            && editor.markdown.reset_input_mode()
        {
            draft.mark_changed();
        }
    }

    fn escape_selection_or_vim(&mut self) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let Ok(editor) = &mut draft.editor else {
            return false;
        };

        let Some(changed) = editor.markdown.escape() else {
            return false;
        };
        if changed {
            draft.mark_changed();
        }

        true
    }

    fn page_editor(&self, paper: &PaperId) -> Option<&MarkdownEditor> {
        let draft = self.draft.as_ref()?;
        let editor = draft.editor.as_ref().ok()?;
        if !self.visible || &draft.paper.id != paper || editor.markdown.vim.searching() {
            return None;
        }

        Some(&editor.markdown)
    }

    pub(super) fn can_link_page(&self, paper: &PaperId) -> bool {
        self.page_editor(paper).is_some()
    }

    pub(super) fn append_quote(
        &mut self,
        paper: &PaperId,
        quote: &str,
        mode: EditorInputMode,
    ) -> bool {
        let Some(draft) = self.draft.as_mut().filter(|draft| &draft.paper.id == paper) else {
            return false;
        };
        let Ok(editor) = &mut draft.editor else {
            return false;
        };

        // An open fence or HTML block can swallow the link. Check before changing
        // the editor so the selection and undo history survive a rejected quote.
        let mut combined = editor.markdown.source();
        combined.push_str("\n\n");
        combined.push_str(quote);
        editor.quote_blocked = !notebook_sources::links(&combined)
            .any(|(range, source)| range.end == combined.len() && source.paper_id() == paper);
        if editor.quote_blocked {
            return false;
        }

        self.append_passage(paper, quote, mode)
    }

    pub(super) fn append_passage(
        &mut self,
        paper: &PaperId,
        passage: &str,
        mode: EditorInputMode,
    ) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        if &draft.paper.id != paper {
            return false;
        }

        let Ok(editor) = &mut draft.editor else {
            return false;
        };

        let markdown = &mut editor.markdown;
        if mode == EditorInputMode::Vim {
            markdown.vim.finish_before_append(markdown.widget.get_mut());
        }

        // Leave a blank line before the passage and another before the next edit.
        let text = markdown.source();
        let separator = if text.ends_with("\n\n") {
            ""
        } else if text.is_empty() || text.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };

        let before = markdown.widget.get_mut().cursor();
        markdown.append(&format!("{separator}{passage}\n\n"));

        if mode == EditorInputMode::Vim {
            let after = markdown.widget.get_mut().cursor();
            markdown.vim.record_append(before, after);
        }

        draft.mark_changed();
        true
    }

    pub(super) fn insert_page_link(&mut self, source: &SourceLink, mode: EditorInputMode) {
        if self.can_link_page(source.paper_id()) {
            self.insert_source(source.markdown_link(), mode);
        }
    }

    pub(super) fn export_text(&self) -> Option<NoteExport> {
        let paper = self.link_paper()?;
        let editor = self.page_editor(&paper.id)?;
        let source = self.store.as_ref()?.path(&paper.id).ok()?;

        Some(NoteExport {
            title: paper.title.clone(),
            text: editor.source(),
            source,
        })
    }

    pub(super) fn citations(&self) -> Option<super::notebook_sources::Citations> {
        let editor = self.page_editor(&self.link_paper()?.id)?;
        Some(super::notebook_sources::Citations::collect(
            &editor.source(),
        ))
    }

    pub(super) fn insert_source(&mut self, markdown: String, mode: EditorInputMode) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        if let Ok(editor) = &mut draft.editor
            && editor.markdown.insert_source(markdown, mode)
        {
            draft.mark_changed();
        }
    }

    pub(super) fn link_paper(&self) -> Option<&Paper> {
        let paper = &self.draft.as_ref()?.paper;
        self.can_link_page(&paper.id).then_some(paper)
    }

    pub(super) fn page_link_at(&self, point: Position) -> Option<SourceLink> {
        let editor = self.draft.as_ref()?.editor.as_ref().ok()?;
        editor.markdown.source_at(point)
    }

    pub(super) fn hover_page_links(&self, frame: &mut Frame, hover: &theme::Hover) {
        if let Some(draft) = &self.draft
            && let Ok(editor) = &draft.editor
        {
            let hybrid = editor.markdown.hybrid.borrow();
            hover.paint_all(frame, hybrid.link_hits.iter().map(|(area, _)| *area));
        }
    }

    pub(super) fn link_at_cursor(&self) -> Option<SourceLink> {
        let editor = &self.draft.as_ref()?.editor.as_ref().ok()?.markdown;
        let widget = editor.widget.borrow();
        let DataCursor(row, column) = widget.cursor();

        // TextArea counts characters per line. Markdown spans count bytes in the whole draft.
        let line_start: usize = widget.lines()[..row]
            .iter()
            .map(|line| line.len() + 1)
            .sum();
        let prefix = widget.lines()[row]
            .chars()
            .take(column)
            .map(char::len_utf8)
            .sum::<usize>();
        let offset = line_start + prefix;

        let markdown = editor.source();
        let mut preceding = None;
        for (range, link) in notebook_sources::links(&markdown) {
            if range.contains(&offset) {
                return Some(link);
            }

            // The caret sits just after a newly inserted link. Prefer a link starting here.
            if range.end == offset {
                preceding = Some(link);
            }
        }

        preceding
    }

    pub(super) fn handle_paste(&mut self, text: &str, mode: EditorInputMode) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let Ok(editor) = &mut draft.editor else {
            return false;
        };

        match editor.markdown.paste(text, mode) {
            Paste::Ignored => false,
            Paste::Search => true,
            Paste::Edited => {
                draft.mark_changed();
                true
            }
        }
    }

    pub(super) fn selection(&self) -> String {
        let Some(editor) = self
            .draft
            .as_ref()
            .and_then(|draft| draft.editor.as_ref().ok())
        else {
            return String::new();
        };
        editor.markdown.selected_text().unwrap_or_default()
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent, mode: EditorInputMode) -> bool {
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            let indentation_key = Indentation::for_key(key).is_some();
            let writing = mode == EditorInputMode::Standard || self.vim_inserting();

            if !(indentation_key && self.editor_loaded() && writing) {
                return false;
            }
        }

        if (key.code, key.modifiers) == (KeyCode::Esc, KeyModifiers::NONE) {
            return self.escape_selection_or_vim();
        }
        let Some(draft) = &mut self.draft else {
            return true;
        };

        if let Ok(editor) = &mut draft.editor
            && editor.markdown.handle_key(key, mode)
        {
            draft.mark_changed();
        }

        true
    }

    pub(super) fn editor_command(&mut self, command: char) {
        if command == EDITOR_RECOVERY_KEY {
            self.recover_failed_draft();
        } else if command == NOTES_RETRY_KEY
            && self.can_retry()
            && let Some(draft) = &mut self.draft
        {
            if draft.editor.is_err() {
                draft.editor = read_editor(&draft.store, &draft.paper, draft.page_count);
            } else {
                draft.retry_save();
            }
        }
    }

    pub(super) fn scroll(&mut self, mouse: MouseEvent, mode: EditorInputMode) -> bool {
        if let Some(draft) = &mut self.draft
            && let Ok(editor) = &mut draft.editor
        {
            editor.markdown.scroll(mouse, mode);
            return true;
        }

        false
    }

    pub(super) fn poll(&mut self, now: Instant) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        if !matches!(draft.save, SaveState::Pending(deadline) if now >= deadline) {
            return false;
        }

        let _ = draft.flush();
        true
    }

    pub(super) fn flush(&mut self) -> io::Result<()> {
        if let Some(draft) = &mut self.draft {
            draft.flush()?;
        }

        Ok(())
    }

    pub(super) fn take_nonempty_write(&mut self) -> Option<Paper> {
        let draft = self.draft.as_mut()?;
        std::mem::take(&mut draft.nonempty_write).then(|| draft.paper.clone())
    }

    pub(super) fn can_recover(&self) -> bool {
        self.draft.as_ref().is_some_and(|draft| {
            matches!(
                draft.save,
                SaveState::Failed(_) | SaveState::CopyFailed { .. }
            )
        })
    }

    pub(super) fn recover_failed_draft(&mut self) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let conflict = match &draft.save {
            SaveState::Failed(error) => is_conflict(error),
            SaveState::CopyFailed { conflict } => *conflict,
            _ => return,
        };

        draft.save = match draft.write_recovery() {
            Ok(path) => SaveState::Recovered { path, conflict },
            Err(_) => SaveState::CopyFailed { conflict },
        };
    }

    // An I/O failure can end the terminal session without the normal quit guard.
    pub(super) fn finish(&mut self) -> io::Result<()> {
        let Some(draft) = &mut self.draft else {
            return Ok(());
        };
        let Err(save_error) = draft.flush() else {
            return Ok(());
        };

        let reason = match draft.write_recovery() {
            Ok(path) => format!("{save_error}. Draft kept at {}", path.display()),
            Err(error) => format!("{save_error}. Could not keep a recovery copy: {error}"),
        };

        Err(io::Error::new(save_error.kind(), reason))
    }

    pub(super) fn save_action(&self) -> Option<(char, &'static str, &'static str)> {
        let draft = self.draft.as_ref()?;
        if matches!(&draft.save, SaveState::Failed(error) if is_conflict(error))
            || matches!(draft.save, SaveState::CopyFailed { .. })
        {
            return Some((EDITOR_RECOVERY_KEY, EDITOR_RECOVERY_HINT, "Keep a copy"));
        }

        self.can_retry()
            .then_some((NOTES_RETRY_KEY, NOTES_RETRY_HINT, "Retry"))
    }

    pub(super) fn save_status(&self) -> Option<&'static str> {
        match &self.draft.as_ref()?.save {
            SaveState::Pending(_) => Some("Note pending"),
            SaveState::Saved => Some("Note saved"),
            _ => None,
        }
    }

    fn can_retry(&self) -> bool {
        self.draft.as_ref().is_some_and(|draft| {
            draft.editor.is_err()
                || matches!(
                    draft.save,
                    SaveState::Failed(_)
                        | SaveState::CopyFailed { .. }
                        | SaveState::Recovered {
                            conflict: false,
                            ..
                        }
                )
        })
    }

    pub(super) fn error(&self) -> Option<String> {
        let draft = self.draft.as_ref()?;
        match &draft.save {
            SaveState::Failed(error) => return Some(save_error(error)),
            SaveState::CopyFailed { .. } => return Some("Unsaved: could not keep a copy".into()),
            SaveState::Recovered { path, .. } => {
                if draft.store.draft_in_library(path) {
                    return Some("Draft kept in All notes".into());
                }

                return Some(format!("Draft kept at {}", path.display()));
            }
            _ => {}
        }
        if self.visible
            && let Err(error) = &draft.editor
        {
            return Some(format!("Could not load notes: {error}"));
        }

        if let Ok(editor) = &draft.editor
            && editor.quote_blocked
        {
            return Some("Close the open Markdown block before quoting".into());
        }

        if let Ok(editor) = &draft.editor
            && editor.conflict
        {
            return Some("Conflicting copy kept in notes/conflicts".into());
        }

        None
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        focused: bool,
        membership_error: Option<&str>,
        mode: EditorInputMode,
        from_all_notes: bool,
    ) {
        let Some(draft) = &self.draft else {
            draw_empty_state(frame, area, "Open a paper to edit notes");
            return;
        };

        let error = self.error().or_else(|| membership_error.map(str::to_owned));
        let mut body = area;
        if let Some(error) = error {
            let reserved = u16::from(draft.editor.is_ok());
            let (mut message, rows) = error_message(error, body, reserved);
            if matches!(draft.save, SaveState::Recovered { .. }) {
                message = message.style(theme::muted());
            }
            frame.render_widget(
                message,
                Rect {
                    height: rows,
                    ..body
                },
            );
            body.y += rows;
            body.height -= rows;
        }

        let Ok(editor) = &draft.editor else {
            return;
        };
        editor
            .markdown
            .draw(frame, body, focused, mode, from_all_notes);
    }
}

fn vim_mode_label(vim: &vim::Vim, width: u16) -> Option<Line<'static>> {
    if let Some(status) = vim.status() {
        return Some(Line::styled(status, theme::text()));
    }

    let mode = vim.label();
    let mode_style = if vim.inserting() {
        theme::text().fg(theme::GREEN).bold()
    } else {
        theme::muted()
    };
    let mut label = Line::from(vec![
        Span::styled("VIM", theme::text().fg(theme::GREEN)),
        Span::raw(" "),
        Span::styled(mode, mode_style),
    ]);

    if label.width() > usize::from(width) {
        label = Line::styled(mode, mode_style);
    }

    (label.width() <= usize::from(width)).then_some(label)
}

pub(super) fn feedback_rows(message: &str, width: u16) -> u16 {
    Paragraph::new(message)
        .wrap(Wrap { trim: true })
        .line_count(width)
        .min(usize::from(MAX_ERROR_ROWS)) as u16
}

fn error_message(error: String, area: Rect, reserved: u16) -> (Paragraph<'static>, u16) {
    let message = Paragraph::new(error)
        .style(theme::text().fg(theme::ERROR))
        .wrap(Wrap { trim: true });
    let available = area.height.saturating_sub(reserved).min(MAX_ERROR_ROWS);
    let rows = message.line_count(area.width).min(usize::from(available)) as u16;
    (message, rows)
}

impl Preview {
    // A narrower citation split rewraps the text and clamps its own scroll offset.
    pub(super) fn reading_context(&self) -> Self {
        Self {
            source: self.source.clone(),
            offset: self.offset,
            paper: self.paper.clone(),
            follow_link: self.follow_link,
            ..Self::default()
        }
    }

    pub(super) fn for_paper(paper: &Paper) -> Self {
        Self {
            paper: Some(LinkedPaper::new(paper, None)),
            ..Self::default()
        }
    }

    pub(super) fn hover_links(&self, frame: &mut Frame, hover: &theme::Hover) {
        hover.paint_all(frame, self.link_hits.iter().map(|(area, _)| *area));
    }

    pub(super) fn with_links(follow_link: fn(&str) -> bool) -> Self {
        Self {
            follow_link: Some(follow_link),
            ..Self::default()
        }
    }

    pub(super) fn link_at(&self, point: Position) -> Option<&str> {
        self.link_hits
            .iter()
            .find_map(|(area, link)| area.contains(point).then_some(link.as_str()))
    }

    pub(super) fn replace_source(&mut self, source: String) {
        if self.source != source {
            self.clear_selection();
            self.source = source;
            self.width = 0;
        }
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::ScrollDown => {
                self.offset = self.offset.saturating_add(1).min(self.scroll_limit);
            }
            MouseEventKind::ScrollUp => self.handle_key(KeyCode::Up.into()),
            _ => {}
        }
    }

    pub(super) fn hide(&mut self) {
        self.clear_selection();
        self.scroll.clear_geometry();
        self.scroll.cancel_drag();
    }

    pub(super) fn cancel_drag(&mut self) {
        self.scroll.cancel_drag();
    }

    pub(super) fn scrollbar_mouse(&mut self, mouse: MouseEvent) -> bool {
        match self.scroll.mouse(mouse) {
            Some(Scroll::To(window)) => self.offset = window.start,
            Some(Scroll::Consumed) => {}
            None => return false,
        }

        true
    }

    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect, focused: bool) {
        self.height = area.height;
        self.link_hits.clear();
        if self.width != area.width {
            self.width = area.width;
            self.rows = preview_rows(
                &self.source,
                self.width,
                self.follow_link,
                self.paper.as_ref(),
            );
            self.rows_with_scrollbar = None;
        }

        let height = usize::from(area.height);
        let layout = if self.rows.lines.len() > height && self.width > 1 {
            self.rows_with_scrollbar.get_or_insert_with(|| {
                preview_rows(
                    &self.source,
                    self.width - 1,
                    self.follow_link,
                    self.paper.as_ref(),
                )
            })
        } else {
            &self.rows
        };

        let lines = &layout.lines;
        self.scroll_limit = lines.len().saturating_sub(height);
        self.offset = self.offset.min(self.scroll_limit);
        let rows = ListRows::single_lines(lines.len(), area.height);
        let body = rows.body(area);
        // Fitted labels can change the rendered byte offsets after a resize.
        if self.selection.body.width != body.width {
            self.selection.reset();
        }
        self.selection.body = body;
        for (visible_row, (line, links)) in lines.iter().skip(self.offset).take(height).enumerate()
        {
            let row = Rect::new(body.x, body.y + visible_row as u16, body.width, 1);
            frame.render_widget(line, row);
            self.selection
                .paint(frame, row, layout, self.offset + visible_row);
            for link in links {
                self.link_hits
                    .push((link.bounds(row), link.destination.clone()));
            }
        }
        self.scroll.draw(frame, area, rows, self.offset, focused);
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) {
        if key.modifiers != KeyModifiers::NONE {
            return;
        }

        let page = usize::from(self.height).max(1);
        self.offset = match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.offset.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.offset.saturating_sub(1),
            KeyCode::PageDown => self.offset.saturating_add(page),
            KeyCode::PageUp => self.offset.saturating_sub(page),
            KeyCode::Home => 0,
            KeyCode::End => usize::MAX,
            _ => self.offset,
        };
    }
}

fn preview_rows(
    source: &str,
    width: u16,
    follow_link: Option<fn(&str) -> bool>,
    paper: Option<&LinkedPaper>,
) -> PreviewRows {
    let width = usize::from(width);
    if let Some(paper) = paper {
        return Markdown::labeled_rows(source, width, |destination, markdown| {
            hybrid::source_label(Some(paper), destination, markdown, width)
        });
    }

    if let Some(follow_link) = follow_link {
        return Markdown::parse_linked(source, width, follow_link).preview_rows(width, false);
    }

    Markdown::parse(source, width).preview_rows(width, false)
}

impl MarkdownEditor {
    pub(super) fn new(text: &str) -> Self {
        Self::with_hybrid(text, Hybrid::default())
    }

    fn with_hybrid(text: &str, hybrid: Hybrid) -> Self {
        let mut widget = editor_widget(text);
        widget.set_max_histories(vim::HISTORY_EDITS);

        Self {
            widget: RefCell::new(widget),
            hybrid: RefCell::new(hybrid),
            vim: vim::Vim::default(),
            drag: None,
        }
    }

    pub(super) fn snapshot(&self) -> Self {
        Self {
            widget: RefCell::new(self.widget.borrow().clone()),
            hybrid: RefCell::default(),
            vim: vim::Vim::default(),
            drag: None,
        }
    }

    pub(super) fn append(&mut self, suffix: &str) {
        let widget = self.widget.get_mut();
        widget.cancel_selection();
        widget.move_cursor(CursorMove::Bottom);
        widget.move_cursor(CursorMove::End);
        widget.insert_str(suffix);
        self.invalidate();
    }

    pub(super) fn inserting(&self) -> bool {
        self.vim.inserting()
    }

    pub(super) fn escape_label(&self) -> Option<&'static str> {
        self.vim.escape_label()
    }

    pub(super) fn reset_input_mode(&mut self) -> bool {
        self.drag = None;
        self.vim.reset(self.widget.get_mut())
    }

    pub(super) fn escape(&mut self) -> Option<bool> {
        self.drag = None;
        if self.widget.get_mut().selection_range().is_some() {
            self.widget.get_mut().cancel_selection();
            return Some(false);
        }
        self.vim.escape(self.widget.get_mut())
    }

    pub(super) fn invalidate(&mut self) {
        self.drag = None;
        self.hybrid.get_mut().invalidate();
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        mut body: Rect,
        focused: bool,
        mode: EditorInputMode,
        from_all_notes: bool,
    ) {
        if body.is_empty() {
            self.hybrid.borrow_mut().invalidate();
            return;
        }

        if mode == EditorInputMode::Vim
            && body.height > 1
            && let Some(label) = vim_mode_label(&self.vim, body.width)
        {
            let status = Rect::new(body.x, body.bottom() - 1, body.width, 1);
            frame.render_widget(label, status);
            body.height -= 1;
        }

        let widget = self.widget.borrow();
        let selection = self.vim.selection(&widget);
        let vim = mode == EditorInputMode::Vim;
        let cursor = if !focused {
            Cursor::Hidden
        } else if vim && self.vim.inserting() {
            Cursor::Insert
        } else {
            Cursor::Block
        };

        let numbers = match (from_all_notes, focused, vim) {
            (true, false, _) => LineNumbers::Hidden,
            (_, _, true) => LineNumbers::Vim,
            (true, true, false) => LineNumbers::Muted,
            _ => LineNumbers::Hidden,
        };

        self.hybrid
            .borrow_mut()
            .draw(frame, body, &widget, cursor, numbers, selection.as_ref());
    }

    // A Vim search accepts pasted text without changing the document.
    pub(super) fn paste(&mut self, text: &str, mode: EditorInputMode) -> Paste {
        let markdown = clipboard_markdown(text);
        if markdown.is_empty() {
            return Paste::Ignored;
        }

        let widget = self.widget.get_mut();
        let changed = match mode {
            EditorInputMode::Standard => widget.insert_str(markdown),
            EditorInputMode::Vim if self.vim.paste_query(&markdown) => return Paste::Search,
            EditorInputMode::Vim => self.vim.paste(widget, markdown),
        };
        if changed {
            Paste::Edited
        } else {
            Paste::Ignored
        }
    }

    pub(super) fn scroll(&mut self, mouse: MouseEvent, mode: EditorInputMode) {
        let down = mouse.kind == MouseEventKind::ScrollDown;
        if mode == EditorInputMode::Vim {
            self.vim.scroll(self.widget.get_mut(), down);
            return;
        }

        self.hybrid
            .get_mut()
            .move_vertical(self.widget.get_mut(), down);
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent, mode: EditorInputMode) -> bool {
        self.drag = None;
        let widget = self.widget.get_mut();
        let hybrid = self.hybrid.get_mut();
        if mode == EditorInputMode::Vim {
            return self.vim.key(widget, key, hybrid.page_rows());
        }

        if key.modifiers == KeyModifiers::NONE {
            match key.code {
                KeyCode::Up | KeyCode::Down => {
                    widget.cancel_selection();
                    hybrid.move_vertical(widget, key.code == KeyCode::Down);
                    return false;
                }
                KeyCode::PageUp | KeyCode::PageDown => {
                    hybrid.page(widget, key.code == KeyCode::PageDown);
                    return false;
                }
                _ => {}
            }
        }

        markdown_editor_key(widget, key)
    }

    pub(super) fn source_at(&self, point: Position) -> Option<SourceLink> {
        let hybrid = self.hybrid.borrow();
        let (_, destination) = hybrid
            .link_hits
            .iter()
            .find(|(area, _)| area.contains(point))?;
        SourceLink::parse_destination(destination)
    }

    pub(super) fn can_insert_source(&self) -> bool {
        !self.vim.searching()
    }

    pub(super) fn insert_source(&mut self, mut link: String, mode: EditorInputMode) -> bool {
        if !self.can_insert_source() {
            return false;
        }
        if self.needs_link_separator() {
            link.insert(0, ' ');
        }

        let return_to_normal = mode == EditorInputMode::Vim && !self.vim.inserting();
        if !matches!(self.paste(&link, mode), Paste::Edited) {
            return false;
        }
        if return_to_normal {
            self.escape();
        }
        true
    }

    fn needs_link_separator(&self) -> bool {
        let widget = self.widget.borrow();
        let DataCursor(row, column) = widget.cursor();

        // An adjacent bang or backslash turns the opening bracket into an image or literal.
        matches!(
            widget.lines()[row].chars().take(column).last(),
            Some('!' | '\\')
        )
    }

    pub(super) fn source(&self) -> String {
        self.widget.borrow().lines().join("\n")
    }
}

impl Draft {
    fn mark_changed(&mut self) {
        if let Ok(editor) = &mut self.editor {
            editor.markdown.invalidate();
            editor.quote_blocked = false;
        }

        self.save = SaveState::Pending(Instant::now() + AUTOSAVE_DELAY);
    }

    fn flush(&mut self) -> io::Result<()> {
        if matches!(
            self.save,
            SaveState::Clean | SaveState::Saved | SaveState::Recovered { .. }
        ) {
            return Ok(());
        }

        self.persist()
    }

    fn retry_save(&mut self) {
        let SaveState::Recovered { path, .. } = &self.save else {
            let _ = self.flush();
            return;
        };

        let recovery_path = path.clone();
        if self.persist().is_err() {
            self.save = SaveState::Recovered {
                path: recovery_path,
                conflict: matches!(&self.save, SaveState::Failed(error) if is_conflict(error)),
            };
        }
    }

    fn persist(&mut self) -> io::Result<()> {
        let editor = self
            .editor
            .as_mut()
            .expect("only a loaded editor can be dirty");
        let text = editor.markdown.source();
        let saved_text = editor.saved_text.as_deref();
        if text == saved_text.unwrap_or_default() {
            self.save = SaveState::Clean;
            return Ok(());
        }

        if let Err(error) = write_note(&self.store, &self.paper, &text, saved_text) {
            let result = io::Error::new(error.kind(), save_error(&error));
            self.save = SaveState::Failed(error);
            return Err(result);
        }

        self.activity.document(
            super::activity::Target::Note(self.paper.id.clone()),
            &self.paper.title,
            saved_text,
            &text,
        );

        self.nonempty_write = !text.trim().is_empty();
        editor.saved_text = Some(text);
        self.save = SaveState::Saved;
        Ok(())
    }

    fn write_recovery(&self) -> io::Result<PathBuf> {
        let editor = self
            .editor
            .as_ref()
            .expect("only a loaded editor can be dirty");
        self.store
            .keep_draft(&self.paper.id, &editor.markdown.source())
    }
}

pub(super) fn clipboard_markdown(text: &str) -> String {
    let mut markdown = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();

    while let Some(character) = characters.next() {
        match character {
            // Some terminals send clipboard line breaks as CR. The editor stores LF.
            '\r' => {
                characters.next_if_eq(&'\n');
                markdown.push('\n');
            }
            '\n' | '\t' => markdown.push(character),
            character if !character.is_control() => markdown.push(character),
            _ => {}
        }
    }

    markdown
}

fn read_editor(
    store: &PaperNotes,
    paper: &Paper,
    page_count: Option<usize>,
) -> io::Result<PaperEditor> {
    let saved_text = store.read(&paper.id)?;
    let conflict = store.conflict(&paper.id)?;

    let text = saved_text.as_deref().unwrap_or_default();
    Ok(PaperEditor {
        markdown: MarkdownEditor::with_hybrid(text, Hybrid::new(paper, page_count)),
        saved_text,
        conflict,
        quote_blocked: false,
    })
}

pub(super) fn editor_widget(text: &str) -> TextArea<'static> {
    // Keep empty lines, including the final newline, when reopening a Markdown file.
    let lines = text.split('\n').map(str::to_owned).collect();
    let mut widget = TextArea::new(lines);
    widget.set_style(theme::text());
    widget.set_cursor_line_style(Style::default());
    widget.set_selection_style(theme::text_selection());
    widget.set_wrap_mode(WrapMode::WordOrGlyph);

    widget
}

enum Indentation {
    Increase,
    Decrease,
}

impl Indentation {
    fn for_key(key: KeyEvent) -> Option<Self> {
        match (key.code, key.modifiers) {
            (KeyCode::Tab, KeyModifiers::NONE) => Some(Self::Increase),
            (KeyCode::Tab, KeyModifiers::SHIFT)
            | (KeyCode::BackTab, KeyModifiers::NONE | KeyModifiers::SHIFT) => Some(Self::Decrease),
            _ => None,
        }
    }
}

pub(super) fn markdown_editor_key(widget: &mut TextArea<'_>, key: KeyEvent) -> bool {
    let Some(indentation) = Indentation::for_key(key) else {
        let before = widget.cursor();
        let changed = super::text::edit_text(widget, key);
        if !changed && widget.cursor() != before {
            super::text::align_caret(widget);
        }
        return changed;
    };
    let DataCursor(row, column) = widget.cursor();
    let width = match indentation {
        Indentation::Increase => widget.indent().len(),
        Indentation::Decrease => outdent_width(&widget.lines()[row], widget.indent().len()),
    };
    if width == 0 {
        return false;
    }

    let adjusted_column = match indentation {
        Indentation::Increase => column + width,
        Indentation::Decrease => column.saturating_sub(width),
    };

    // TextArea uses u16 coordinates for jumps. Check before modifying the line.
    let (Ok(row), Ok(adjusted_column)) = (u16::try_from(row), u16::try_from(adjusted_column))
    else {
        return false;
    };

    widget.cancel_selection();
    widget.move_cursor(CursorMove::Head);
    let changed = match indentation {
        Indentation::Increase => widget.insert_str(widget.indent()),
        Indentation::Decrease => {
            // Deleting text through TextArea also changes its clipboard.
            let clipboard = widget.yank_text();
            let changed = widget.delete_str(width);
            widget.set_yank_text(clipboard);
            changed
        }
    };
    widget.move_cursor(CursorMove::Jump(row, adjusted_column));

    changed
}

fn outdent_width(line: &str, indent_width: usize) -> usize {
    let mut width = 0;
    for byte in line.bytes().take(indent_width) {
        match byte {
            b' ' => width += 1,
            // A leading tab advances to the end of this indentation level.
            b'\t' => return width + 1,
            _ => break,
        }
    }

    width
}

pub(super) fn draw_editor(frame: &mut Frame, area: Rect, widget: &mut TextArea<'_>, focused: bool) {
    let cursor = if focused {
        Style::new().fg(theme::CANVAS).bg(theme::FOCUS)
    } else {
        Style::default()
    };
    widget.set_cursor_style(cursor);
    frame.render_widget(&*widget, area);
}

pub(super) fn write_note(
    store: &PaperNotes,
    paper: &Paper,
    text: &str,
    saved_text: Option<&str>,
) -> io::Result<()> {
    let path = store.path(&paper.id)?;
    fs::create_dir_all(store.directory())?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_file_name(WRITE_LOCK_FILE))?;

    // Hold the lock through replacement, but never wait for it on the UI thread.
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            "notes are locked by another process",
        ),
        TryLockError::Error(error) => error,
    })?;

    let result = store
        .remember(paper)
        .and_then(|_| stage_note(store.directory(), text))
        .and_then(|staged| replace_if_unchanged(staged, &path, text, saved_text));

    // A child starting during a save can still hold a copy of this file descriptor.
    // Release the lock as soon as the save finishes, even if that copy is still open.
    let unlocked = lock.unlock();
    result.and(unlocked)
}

fn stage_note(directory: &Path, text: &str) -> io::Result<NamedTempFile> {
    let mut staged = NamedTempFile::new_in(directory)?;
    staged.write_all(text.as_bytes())?;
    staged.as_file().sync_all()?;
    Ok(staged)
}

fn replace_if_unchanged(
    staged: NamedTempFile,
    path: &Path,
    text: &str,
    saved_text: Option<&str>,
) -> io::Result<()> {
    // External editors do not take the notes lock. Check after the slow write and sync.
    let current_text = read_markdown(path)?;
    if current_text.as_deref() == Some(text) {
        return Ok(());
    }
    if current_text.as_deref() != saved_text {
        return Err(io::Error::other(NoteConflict));
    }

    if saved_text.is_some() {
        staged.persist(path).map_err(|error| error.error)?;
    } else {
        staged
            .persist_noclobber(path)
            .map_err(|error| error.error)?;
    }

    Ok(())
}

#[derive(Debug)]
struct NoteConflict;

impl std::fmt::Display for NoteConflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("notes changed on disk")
    }
}

impl std::error::Error for NoteConflict {}

fn is_conflict(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|cause| cause.is::<NoteConflict>())
}

fn save_error(error: &io::Error) -> String {
    if is_conflict(error) {
        return "Unsaved: notes changed on disk".into();
    }

    let cause = match error.kind() {
        io::ErrorKind::PermissionDenied => "Permission denied",
        io::ErrorKind::ReadOnlyFilesystem => "Read-only folder",
        io::ErrorKind::StorageFull => "Disk full",
        io::ErrorKind::WouldBlock => "notes are locked",
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => "Notes folder unavailable",
        _ => "Write failed",
    };
    format!("Could not save notes: {cause}")
}

#[test]
fn save_errors_explain_the_write_failure_without_exposing_the_path() {
    for (kind, reason) in [
        (io::ErrorKind::PermissionDenied, "Permission denied"),
        (io::ErrorKind::ReadOnlyFilesystem, "Read-only folder"),
        (io::ErrorKind::StorageFull, "Disk full"),
    ] {
        let error = io::Error::new(kind, "writing /private/library/notes/paper.md");
        assert_eq!(
            save_error(&error),
            format!("Could not save notes: {reason}")
        );
    }
}

#[test]
fn an_external_edit_during_note_staging_survives_publication_and_retry() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("2501.01234v1.notes.md");
    let original = "# Field notes\n";
    let draft = "# Field notes\n\nFigure 2 shows a second peak.\n";
    let external = "# Field notes\n\nCorrection from the second observer.\n";
    fs::write(&path, original).unwrap();

    let staged = stage_note(profile.path(), draft).unwrap();
    fs::write(&path, external).unwrap();
    let error = replace_if_unchanged(staged, &path, draft, Some(original)).unwrap_err();
    assert!(error.to_string().contains("notes changed on disk"));
    assert_eq!(fs::read_to_string(&path).unwrap(), external);

    let retry = stage_note(profile.path(), draft).unwrap();
    assert!(replace_if_unchanged(retry, &path, draft, Some(original)).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), external);

    let combined = format!("{external}\nFigure 2 shows a second peak.\n");
    let merged = stage_note(profile.path(), &combined).unwrap();
    replace_if_unchanged(merged, &path, &combined, Some(external)).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), combined);
}
