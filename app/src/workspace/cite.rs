use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Constraint, Position, Rect},
    text::Line,
};

use crate::{
    citation::{CitationStyle, format_set, missing_fields},
    paper::Paper,
    scrollbar::{ListRows, ListScroll, Scroll},
    theme,
};

use super::paper_information::{Layout, Selection};
use super::{Focus, Workspace, sidebar::Destination, text::truncate, view};

pub(super) const KEY: char = 'y';
pub(super) const HINT: &str = "y";

const WIDTH: u16 = 86;
const HEIGHT: u16 = 23;
const WHEEL_ROWS: usize = 3;
const COMPACT_STYLE_WIDTH: u16 = "Chicago".len() as u16;
const INLINE_STYLE_WIDTH: u16 = COMPACT_STYLE_WIDTH + 3;

#[derive(Default)]
struct Controls {
    area: Rect,
    styles: Vec<(Rect, usize)>,
    copy: Rect,
    excerpt: Rect,
    close: Rect,
    format: Rect,
    format_hidden: bool,
}

enum Action {
    Close,
    Copy(Option<String>),
    Stay,
}

enum CopyState {
    Idle,
    Busy,
    Writing,
    Copied,
    Failed,
}

pub(super) struct Dialog {
    title: String,
    edition: String,
    layout: RefCell<Layout>,
    selection: Selection,
    auto_copy: bool,
    copying_selection: bool,
    missing: String,
    entries: Vec<String>,
    selected: usize,
    copy: CopyState,
    controls: RefCell<Controls>,
    scrollbar: RefCell<ListScroll>,
    start: Cell<usize>,
    limit: Cell<usize>,
    page: Cell<usize>,
}

impl Workspace {
    pub(super) fn cite_target(&self) -> Option<&Paper> {
        if self.focus.get() != Focus::Content {
            return None;
        }
        if self.browse.is_some() && self.discovery.paper_has_focus() {
            return self.discovery.selected_paper();
        }
        if self.reader.is_some() || self.destination == Destination::ManageProjects {
            return None;
        }
        self.action_target().map(|(paper, _)| paper)
    }

    pub(super) fn cite_selected(&mut self) {
        if let Some(paper) = self.cite_target().cloned() {
            self.open_citation(&paper);
        }
    }

    pub(crate) fn open_citation(&mut self, paper: &Paper) {
        self.prefix.cancel();
        self.cite = Some(Dialog::new(paper));
    }

    pub(super) fn handle_cite(&mut self, event: Event) {
        let Some(dialog) = &mut self.cite else {
            return;
        };

        dialog.auto_copy = self.editor_settings.auto_copy;
        dialog.selection.prefix_key = self.editor_settings.prefix_key;
        match dialog.handle(event) {
            Action::Stay => {}
            Action::Close => self.cite = None,
            Action::Copy(_) if self.cite_write_pending => {
                dialog.copy = CopyState::Busy;
            }
            Action::Copy(selection) => {
                dialog.copying_selection = selection.is_some();
                let text = selection.unwrap_or_else(|| dialog.entries[dialog.selected].clone());
                self.graphics.get_mut().copy_citation(text);
                self.cite_write_pending = true;
                dialog.copy = CopyState::Writing;
            }
        }
    }

    // The clipboard helper can outlive its dialog. Only acknowledge its originating copy.
    pub(super) fn poll_cite_write(&mut self) -> bool {
        let Some(copied) = self.graphics.get_mut().take_citation_result() else {
            return false;
        };
        self.finish_cite_write(copied)
    }

    fn finish_cite_write(&mut self, copied: bool) -> bool {
        self.cite_write_pending = false;
        let Some(dialog) = &mut self.cite else {
            return false;
        };

        match dialog.copy {
            CopyState::Writing if copied => dialog.copy = CopyState::Copied,
            CopyState::Writing => dialog.copy = CopyState::Failed,
            CopyState::Busy => dialog.copy = CopyState::Idle,
            _ => return false,
        }
        true
    }
}

pub(super) fn requested(event: &Event, button: Rect) -> bool {
    if button.is_empty() {
        return false;
    }

    match event {
        Event::Key(key) => key.code == KeyCode::Char(KEY) && key.modifiers.is_empty(),
        Event::Mouse(mouse) => {
            mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && button.contains(Position::new(mouse.column, mouse.row))
        }
        _ => false,
    }
}

impl Dialog {
    fn new(paper: &Paper) -> Self {
        let missing = missing_fields(paper);
        let entries = CitationStyle::ALL
            .into_iter()
            .map(|style| format_set(&[paper], style))
            .collect();

        Self {
            title: paper.title.split_whitespace().collect::<Vec<_>>().join(" "),
            layout: RefCell::default(),
            selection: Selection::default(),
            auto_copy: false,
            copying_selection: false,
            edition: match paper.id {
                crate::paper::PaperId::Zotero { .. } => crate::citation::short_label(paper),
                _ => paper.id.label(),
            },
            missing: if missing.is_empty() {
                String::new()
            } else {
                format!("Missing {}", missing.join(", "))
            },
            entries,
            selected: 0,
            copy: CopyState::Idle,
            controls: RefCell::default(),
            scrollbar: RefCell::default(),
            start: Cell::default(),
            limit: Cell::default(),
            page: Cell::default(),
        }
    }

    fn select(&mut self, index: usize) {
        if self.selected != index {
            self.selected = index;
            self.selection = Selection::default();
            *self.layout.get_mut() = Layout::default();
            self.scrollbar.get_mut().cancel_drag();
            self.start.set(0);
            self.copy = CopyState::Idle;
        }
    }

    pub(super) fn cancel_drag(&mut self) {
        self.selection.drag = None;
        self.scrollbar.get_mut().cancel_drag();
    }

    pub(super) fn scroll_drag(&mut self, now: Instant) -> bool {
        self.selection
            .scroll_drag(self.layout.get_mut(), &self.start, self.limit.get(), now)
    }

    fn copy_selection(&mut self) -> Action {
        self.selection
            .text(self.layout.get_mut())
            .map_or(Action::Stay, |text| Action::Copy(Some(text)))
    }

    fn dismiss(&mut self) -> Action {
        if self.selection.active {
            self.selection = Selection::default();
            self.copy = CopyState::Idle;
            Action::Stay
        } else {
            Action::Close
        }
    }

    fn press(&mut self, point: Position) -> Action {
        let controls = self.controls.get_mut();
        if !controls.area.contains(point) {
            return Action::Close;
        }
        if controls.close.contains(point) {
            return self.dismiss();
        }

        if controls.format.contains(point) {
            self.select((self.selected + 1) % self.entries.len());
        } else if let Some(&(_, index)) = controls
            .styles
            .iter()
            .find(|(rect, _)| rect.contains(point))
        {
            self.select(index);
        } else if let Some(index) = self.layout.get_mut().hit(point, self.start.get(), false) {
            self.selection.press(self.layout.get_mut(), index, point);
            self.copy = CopyState::Idle;
        } else if !matches!(self.copy, CopyState::Writing) {
            if controls.excerpt.contains(point) {
                return self.copy_selection();
            }
            if controls.copy.contains(point) {
                return Action::Copy(None);
            }
            self.selection = Selection::default();
            self.copy = CopyState::Idle;
        }
        Action::Stay
    }

    fn handle(&mut self, event: Event) -> Action {
        let start = self.start.get();
        let count = self.entries.len();
        let writing = matches!(self.copy, CopyState::Writing);
        let can_select = !self.controls.borrow().format_hidden;
        let next = match event {
            Event::Key(key) => {
                self.cancel_drag();
                if self.selection.arm_prefix(key) {
                    return Action::Stay;
                }

                if let Some(row) = self.selection.step(self.layout.get_mut(), key, start) {
                    self.copy = CopyState::Idle;
                    self.reveal(row);
                    return Action::Stay;
                }

                match key.code {
                    KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL && !writing => {
                        return self.copy_selection();
                    }
                    KeyCode::Esc => return self.dismiss(),
                    KeyCode::BackTab if can_select => {
                        self.select((self.selected + count - 1) % count);
                        return Action::Stay;
                    }
                    _ if !key.modifiers.is_empty() => return Action::Stay,
                    KeyCode::Char('y') if !writing => return self.copy_selection(),
                    KeyCode::Left | KeyCode::Char('h') if can_select => {
                        self.select((self.selected + count - 1) % count);
                        return Action::Stay;
                    }
                    KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') if can_select => {
                        self.select((self.selected + 1) % count);
                        return Action::Stay;
                    }
                    KeyCode::Enter if !writing && !self.controls.borrow().copy.is_empty() => {
                        return Action::Copy(None);
                    }
                    KeyCode::Up | KeyCode::Char('k') => start.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => start + 1,
                    KeyCode::PageUp => start.saturating_sub(self.page.get()),
                    KeyCode::PageDown => start + self.page.get(),
                    KeyCode::Home => 0,
                    KeyCode::End => self.limit.get(),
                    _ => return Action::Stay,
                }
            }
            Event::Mouse(mouse) => {
                let point = Position::new(mouse.column, mouse.row);
                let release = mouse.kind == MouseEventKind::Up(MouseButton::Left);
                if let Some(previous) = self.selection.drag
                    && (release || mouse.kind == MouseEventKind::Drag(MouseButton::Left))
                {
                    let layout = self.layout.get_mut();
                    if previous != point {
                        self.selection.extend(layout, point, start);
                    }
                    self.selection.drag = (!release).then_some(point);
                    if release && self.auto_copy && !writing && layout.area.contains(point) {
                        return self.copy_selection();
                    }
                    return Action::Stay;
                }

                if let Some(scroll) = self.scrollbar.get_mut().mouse(mouse) {
                    if let Scroll::To(window) = scroll {
                        self.start.set(window.start);
                    }
                    return Action::Stay;
                }
                match mouse.kind {
                    MouseEventKind::ScrollUp => start.saturating_sub(WHEEL_ROWS),
                    MouseEventKind::ScrollDown => start + WHEEL_ROWS,
                    MouseEventKind::Down(MouseButton::Left) => return self.press(point),
                    _ => return Action::Stay,
                }
            }
            _ => return Action::Stay,
        };
        self.start.set(next.min(self.limit.get()));
        Action::Stay
    }
}

impl Dialog {
    pub(super) fn draw(&self, frame: &mut Frame) {
        let screen = frame.area();
        let area = screen.centered(
            Constraint::Length(WIDTH.min(screen.width)),
            Constraint::Length(HEIGHT.min(screen.height)),
        );
        let mut controls = self.controls.borrow_mut();
        *controls = Controls {
            area,
            ..Controls::default()
        };
        theme::draw_dialog(frame, area, "Cite paper");

        let content = view::dialog_content(area);
        let [mut body, rule, footer] =
            view::shortcut_rows(content, u16::from(content.height > 1), 1);
        controls.format_hidden = body.is_empty()
            || body.width < COMPACT_STYLE_WIDTH
            || (body.height == 1 && body.width < INLINE_STYLE_WIDTH);
        self.draw_footer(frame, footer, &mut controls);
        view::draw_footer_rule(frame, rule);

        if body.height >= 7 && !self.title.is_empty() {
            let title = truncate(&self.title, body.width.into());
            frame.render_widget(Line::styled(title, theme::dialog().bold()), body);
            body = view::below_header(body, 1);
        }
        if body.height >= 5 {
            let edition = truncate(&self.edition, usize::from(body.width));
            frame.render_widget(Line::styled(edition, theme::muted()), body);
            body = view::below_header(body, if body.height >= 9 { 2 } else { 1 });
        }
        if body.height == 1 && !controls.format_hidden {
            let width = self.draw_current_style(
                frame,
                Rect {
                    width: COMPACT_STYLE_WIDTH,
                    ..body
                },
                &mut controls,
            );
            body.x += width + 1;
            body.width -= width + 1;
        } else if body.height >= 2 && !controls.format_hidden {
            self.draw_styles(frame, body, &mut controls);
            let used = if body.height >= 5 { 2 } else { 1 };
            body.y += used;
            body.height -= used;
        }

        let (message, color) = match self.copy {
            CopyState::Busy => ("Finishing previous copy…", theme::MUTED),
            CopyState::Writing => ("Copying…", theme::MUTED),
            CopyState::Failed => ("Clipboard unavailable. Try again.", theme::ERROR),
            CopyState::Copied if self.copying_selection => ("Selection copied", theme::GREEN),
            CopyState::Copied => ("Citation copied", theme::GREEN),
            CopyState::Idle => (self.missing.as_str(), theme::ATTENTION),
        };
        if body.height > 1 && (!message.is_empty() || body.height >= 5) {
            body.height -= 1;
            let status = Rect::new(body.x, body.bottom(), body.width, 1);
            frame.render_widget(
                Line::styled(
                    truncate(message, body.width.into()),
                    theme::dialog().fg(color),
                ),
                status,
            );
        }
        self.draw_preview(frame, body);
    }

    pub(super) fn hover(&self, frame: &mut Frame, hover: &theme::Hover) {
        let controls = self.controls.borrow();
        hover.paint(frame, controls.close);
        hover.paint(frame, controls.format);
        if !matches!(self.copy, CopyState::Writing) {
            hover.paint_all(frame, [controls.copy, controls.excerpt]);
        }
        for &(area, index) in &controls.styles {
            if index != self.selected {
                hover.paint(frame, area);
            }
        }
    }

    fn draw_styles(&self, frame: &mut Frame, row: Rect, controls: &mut Controls) {
        let styles = CitationStyle::ALL;
        let total: usize = styles.iter().map(|style| style.label().len() + 2).sum();
        if total > usize::from(row.width) {
            self.draw_current_style(frame, row, controls);
            return;
        }

        let mut x = row.x;
        for (index, style) in styles.into_iter().enumerate() {
            let active = index == self.selected;
            let label = format!(" {} ", style.label());
            let width = label.len() as u16;
            let bounds = Rect::new(x, row.y, width, 1);
            frame.render_widget(Line::styled(label, theme::active_tab(active)), bounds);
            controls.styles.push((bounds, index));
            x += width;
        }
    }

    fn draw_current_style(&self, frame: &mut Frame, row: Rect, controls: &mut Controls) -> u16 {
        let style = CitationStyle::ALL[self.selected];
        let name = match style {
            CitationStyle::Chicago if usize::from(row.width) < style.label().len() => "Chicago",
            _ => style.label(),
        };
        let active = theme::active_tab(true);
        let switch = controls.format.is_empty();
        let format = theme::keycap_action("Tab", "Format", theme::dialog());
        if switch && name.len() + 1 + format.width() <= usize::from(row.width) {
            let width = format.width() as u16;
            controls.format = Rect::new(row.right() - width, row.y, width, 1);
            frame.render_widget(format, controls.format);
        }

        let key = theme::keycap_action("Tab", name, active);
        let label = if switch && controls.format.is_empty() && key.width() <= usize::from(row.width)
        {
            key
        } else {
            Line::styled(name, active)
        };

        let bounds = Rect::new(row.x, row.y, label.width() as u16, 1);
        if switch && controls.format.is_empty() {
            controls.format = bounds;
        }
        frame.render_widget(label, bounds);
        bounds.width
    }

    fn preview(&self, width: u16) -> Layout {
        let width = width.max(1);
        let mut layout = Layout::default();
        let bibtex = CitationStyle::ALL[self.selected] == CitationStyle::Bibtex;
        let normal = theme::dialog();
        for line in self.entries[self.selected].lines() {
            let field = line.split_once(" = ").filter(|_| bibtex);
            let indent = field.map_or(0, |(name, _)| name.cell_width() + " = {".cell_width());
            let first = layout.glyphs.len();

            layout.height =
                layout.add_wrapped(line, 0, layout.height, width, normal, indent.min(width / 2));
            if let Some((name, _)) = field {
                let name_end = layout.text.len() - line.len() + name.len();
                for glyph in &mut layout.glyphs[first..] {
                    if glyph.bytes.start >= name_end {
                        break;
                    }
                    glyph.style = normal.fg(theme::TEAL);
                }
            } else if bibtex && line.starts_with('@') {
                for glyph in &mut layout.glyphs[first..] {
                    glyph.style = normal.bold();
                }
            }
        }
        layout
    }

    fn reveal(&self, row: usize) {
        let start = self.start.get().min(row);
        let bottom = (row + 1).saturating_sub(self.page.get().max(1));
        self.start.set(start.max(bottom).min(self.limit.get()));
    }

    fn draw_preview(&self, frame: &mut Frame, area: Rect) {
        let mut layout = self.layout.borrow_mut();
        if layout.bounds != area || layout.text.is_empty() {
            *layout = self.preview(area.width);
            let body = ListRows::single_lines(layout.height, area.height).body(area);
            if body.width != area.width {
                *layout = self.preview(body.width);
            }
            layout.bounds = area;
            layout.area = body;
            self.page.set(usize::from(body.height));
            self.limit
                .set(layout.height.saturating_sub(self.page.get()));
            self.start.set(self.start.get().min(self.limit.get()));
            if let Some(row) = self.selection.cursor_row(&layout) {
                self.reveal(row);
            }
        }

        let start = self.start.get();
        let rows = ListRows::single_lines(layout.height, area.height);
        layout.draw(frame, start, self.selection.range(&layout), None);
        self.scrollbar
            .borrow_mut()
            .draw(frame, area, rows, start, true);
    }

    fn draw_footer(&self, frame: &mut Frame, footer: Rect, controls: &mut Controls) {
        let mut x = footer.x;
        let full_width = if self.selection.active { 71 } else { 52 };
        let compact = footer.width < full_width;
        let label = if compact { "Copy" } else { "Copy citation" };
        let copy = theme::dialog_keys(&[("Enter", label)], true);
        let escape = if self.selection.active {
            "Clear"
        } else {
            "Back"
        };
        let close = theme::keycap_action("Esc", escape, theme::dialog());
        let format = theme::keycap_action("Tab", "Format", theme::dialog());

        for (line, target) in [(copy, &mut controls.copy), (close, &mut controls.close)] {
            let width = line.width() as u16;
            if width > footer.right().saturating_sub(x) {
                continue;
            }
            *target = Rect::new(x, footer.y, width, footer.height);
            frame.render_widget(line, *target);
            x = target.right().saturating_add(2);
        }
        if self.selection.active {
            let label = if compact {
                "Selection"
            } else {
                "Copy selection"
            };
            let excerpt = theme::keycap_action("y", label, theme::dialog());
            if excerpt.width() <= usize::from(footer.right().saturating_sub(x)) {
                controls.excerpt = Rect::new(x, footer.y, excerpt.width() as u16, footer.height);
                frame.render_widget(excerpt, controls.excerpt);
                x = controls.excerpt.right().saturating_add(2);
            }
        }
        if format.width() <= usize::from(footer.right().saturating_sub(x)) {
            controls.format = Rect::new(x, footer.y, format.width() as u16, footer.height);
            frame.render_widget(format, controls.format);
        }
    }
}

#[cfg(test)]
mod tests;
