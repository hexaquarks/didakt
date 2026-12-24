use std::{
    cell::{Cell, RefCell},
    thread::{self, JoinHandle},
};

use crossterm::event::{Event, KeyCode, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::Line,
    widgets::{Block, Clear, Paragraph},
};

use crate::{
    citation::{CitationStyle, format_set, missing_fields},
    page_graphics::clipboard,
    paper::Paper,
    scrollbar::{ListRows, ListScroll, Scroll},
    theme,
};

use super::{Workspace, text::truncate, view};

pub(super) const KEY: char = 'y';
pub(super) const HINT: &str = "y";

const WIDTH: u16 = 78;
const HEIGHT: u16 = 19;
const WHEEL_ROWS: usize = 3;

#[derive(Default)]
struct Controls {
    area: Rect,
    styles: Vec<(Rect, usize)>,
    copy: Rect,
    close: Rect,
    format: Rect,
}

enum CopyState {
    Idle,
    Writing(JoinHandle<bool>),
    Copied,
    Failed,
}

pub(super) struct Dialog {
    edition: String,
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
    pub(crate) fn open_citation(&mut self, paper: &Paper) {
        self.prefix.cancel();
        self.cite = Some(Dialog::new(paper));
    }

    pub(super) fn handle_cite(&mut self, event: Event) {
        if let Some(dialog) = &mut self.cite
            && dialog.handle(event)
        {
            self.cite = None;
        }
    }
}

pub(super) fn requested(event: &Event, button: Rect) -> bool {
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
            edition: paper.id.label(),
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
            self.start.set(0);
            self.copy = CopyState::Idle;
        }
    }

    fn copy(&mut self) {
        let text = self.entries[self.selected].clone();
        let worker = thread::Builder::new()
            .name("copy citation".into())
            .spawn(move || clipboard::write(&text).is_ok());
        self.copy = match worker {
            Ok(worker) => CopyState::Writing(worker),
            Err(_) => CopyState::Failed,
        };
    }

    pub(super) fn poll(&mut self) -> bool {
        let CopyState::Writing(worker) = &self.copy else {
            return false;
        };
        if !worker.is_finished() {
            return false;
        }

        if let CopyState::Writing(worker) = std::mem::replace(&mut self.copy, CopyState::Failed)
            && worker.join().unwrap_or(false)
        {
            self.copy = CopyState::Copied;
        }
        true
    }

    fn handle(&mut self, event: Event) -> bool {
        let start = self.start.get();
        let count = self.entries.len();
        let writing = matches!(self.copy, CopyState::Writing(_));
        let next = match event {
            Event::Key(key) => {
                self.scrollbar.get_mut().cancel_drag();
                match key.code {
                    KeyCode::Esc => return true,
                    KeyCode::BackTab if !writing => {
                        self.select((self.selected + count - 1) % count);
                        return false;
                    }
                    _ if !key.modifiers.is_empty() => return false,
                    KeyCode::Left | KeyCode::Char('h') if !writing => {
                        self.select((self.selected + count - 1) % count);
                        return false;
                    }
                    KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') if !writing => {
                        self.select((self.selected + 1) % count);
                        return false;
                    }
                    KeyCode::Enter if !writing => {
                        self.copy();
                        return false;
                    }
                    KeyCode::Up | KeyCode::Char('k') => start.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => start + 1,
                    KeyCode::PageUp => start.saturating_sub(self.page.get()),
                    KeyCode::PageDown => start + self.page.get(),
                    KeyCode::Home => 0,
                    KeyCode::End => self.limit.get(),
                    _ => return false,
                }
            }
            Event::Mouse(mouse) => {
                if let Some(scroll) = self.scrollbar.get_mut().mouse(mouse) {
                    if let Scroll::To(window) = scroll {
                        self.start.set(window.start);
                    }
                    return false;
                }
                match mouse.kind {
                    MouseEventKind::ScrollUp => start.saturating_sub(WHEEL_ROWS),
                    MouseEventKind::ScrollDown => start + WHEEL_ROWS,
                    MouseEventKind::Down(MouseButton::Left) => {
                        let point = Position::new(mouse.column, mouse.row);
                        let controls = self.controls.get_mut();
                        if controls.close.contains(point) || !controls.area.contains(point) {
                            return true;
                        }
                        if !writing {
                            if controls.copy.contains(point) {
                                self.copy();
                            } else if controls.format.contains(point) {
                                self.select((self.selected + 1) % count);
                            } else if let Some(&(_, index)) = controls
                                .styles
                                .iter()
                                .find(|(rect, _)| rect.contains(point))
                            {
                                self.select(index);
                            }
                        }
                        return false;
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
        self.start.set(next.min(self.limit.get()));
        false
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
        let block = Block::bordered()
            .border_style(theme::focus_rail(true))
            .style(theme::dialog())
            .title(Line::styled(" Cite paper ", theme::dialog_title()));
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);

        let [mut body, rule, footer] = view::shortcut_rows(view::dialog_content(area), 1, 1);
        self.draw_footer(frame, footer, &mut controls);
        view::draw_footer_rule(frame, rule);

        if body.height >= 5 {
            let edition = truncate(&self.edition, usize::from(body.width));
            frame.render_widget(Line::styled(edition, theme::muted()), body);
            body.y += 1;
            body.height -= 1;
        }
        if body.height >= 2 {
            self.draw_styles(frame, body, &mut controls);
            let used = if body.height >= 5 { 2 } else { 1 };
            body.y += used;
            body.height -= used;
        }

        let (message, color) = match self.copy {
            CopyState::Writing(_) => ("Copying…", theme::MUTED),
            CopyState::Failed => ("Clipboard unavailable. Try again.", theme::ERROR),
            CopyState::Copied => ("Citation copied", theme::GREEN),
            CopyState::Idle => (self.missing.as_str(), theme::ATTENTION),
        };
        if body.height > 1 && !message.is_empty() {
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

    fn draw_styles(&self, frame: &mut Frame, row: Rect, controls: &mut Controls) {
        let styles = CitationStyle::ALL;
        let total: usize = styles.iter().map(|style| style.label().len() + 2).sum();
        let mut x = row.x;
        for (index, style) in styles.into_iter().enumerate() {
            let active = index == self.selected;
            if total > usize::from(row.width) && !active {
                continue;
            }
            let label = format!(" {} ", style.label());
            let width = (label.len() as u16).min(row.width);
            let bounds = Rect::new(x, row.y, width, 1);
            frame.render_widget(Line::styled(label, theme::active_tab(active)), bounds);
            controls.styles.push((bounds, index));
            x += width;
        }
    }

    fn draw_preview(&self, frame: &mut Frame, area: Rect) {
        let wrap = |width: u16| {
            self.entries[self.selected]
                .lines()
                .flat_map(|line| textwrap::wrap(line, usize::from(width.max(1))))
                .map(Line::raw)
                .collect::<Vec<_>>()
        };
        let mut lines = wrap(area.width);
        let body = ListRows::single_lines(lines.len(), area.height).body(area);
        if body.width != area.width {
            lines = wrap(body.width);
        }

        let page = usize::from(area.height);
        self.page.set(page);
        self.limit.set(lines.len().saturating_sub(page));
        let start = self.start.get().min(self.limit.get());
        self.start.set(start);

        let rows = ListRows::single_lines(lines.len(), area.height);
        let visible: Vec<_> = lines.into_iter().skip(start).take(page).collect();
        frame.render_widget(Paragraph::new(visible), body);
        self.scrollbar
            .borrow_mut()
            .draw(frame, area, rows, start, true);
    }

    fn draw_footer(&self, frame: &mut Frame, footer: Rect, controls: &mut Controls) {
        let mut x = footer.x;
        let compact = footer.width < 52;
        let label = if compact { "Copy" } else { "Copy citation" };
        let copy = theme::keycap_action("Enter", label, theme::primary_action());
        let close = theme::keycap_action("Esc", "Back", theme::dialog());
        let format = theme::keycap_action("Tab", "Format", theme::dialog());

        for (line, target) in [(copy, &mut controls.copy), (close, &mut controls.close)] {
            let width = (line.width() as u16).min(footer.right().saturating_sub(x));
            *target = Rect::new(x, footer.y, width, footer.height);
            frame.render_widget(line, *target);
            x = target.right().saturating_add(2);
        }
        if format.width() <= usize::from(footer.right().saturating_sub(x)) {
            controls.format = Rect::new(x, footer.y, format.width() as u16, footer.height);
            frame.render_widget(format, controls.format);
        }
    }
}
