use std::cell::{Cell, RefCell};

use crossterm::event::{Event, KeyCode, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::Line,
    widgets::Paragraph,
};

use crate::{
    citation::{CitationStyle, format_set, missing_fields},
    paper::Paper,
    scrollbar::{ListRows, ListScroll, Scroll},
    theme,
};

use super::{Focus, Workspace, sidebar::Destination, text::truncate, view};

pub(super) const KEY: char = 'y';
pub(super) const HINT: &str = "y";

const WIDTH: u16 = 78;
const HEIGHT: u16 = 19;
const WHEEL_ROWS: usize = 3;
const COMPACT_STYLE_WIDTH: u16 = "Chicago".len() as u16;
const INLINE_STYLE_WIDTH: u16 = COMPACT_STYLE_WIDTH + 3;

#[derive(Default)]
struct Controls {
    area: Rect,
    styles: Vec<(Rect, usize)>,
    copy: Rect,
    close: Rect,
    format: Rect,
    format_hidden: bool,
}

enum Action {
    Close,
    Copy,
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

        match dialog.handle(event) {
            Action::Stay => {}
            Action::Close => self.cite = None,
            Action::Copy if self.cite_write_pending => dialog.copy = CopyState::Busy,
            Action::Copy => {
                let text = dialog.entries[dialog.selected].clone();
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
            self.start.set(0);
            self.copy = CopyState::Idle;
        }
    }

    fn handle(&mut self, event: Event) -> Action {
        let start = self.start.get();
        let count = self.entries.len();
        let writing = matches!(self.copy, CopyState::Writing);
        let can_select = !writing && !self.controls.borrow().format_hidden;
        let next = match event {
            Event::Key(key) => {
                self.scrollbar.get_mut().cancel_drag();
                match key.code {
                    KeyCode::Esc => return Action::Close,
                    KeyCode::BackTab if can_select => {
                        self.select((self.selected + count - 1) % count);
                        return Action::Stay;
                    }
                    _ if !key.modifiers.is_empty() => return Action::Stay,
                    KeyCode::Left | KeyCode::Char('h') if can_select => {
                        self.select((self.selected + count - 1) % count);
                        return Action::Stay;
                    }
                    KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') if can_select => {
                        self.select((self.selected + 1) % count);
                        return Action::Stay;
                    }
                    KeyCode::Enter if !writing && !self.controls.borrow().copy.is_empty() => {
                        return Action::Copy;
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
                if let Some(scroll) = self.scrollbar.get_mut().mouse(mouse) {
                    if let Scroll::To(window) = scroll {
                        self.start.set(window.start);
                    }
                    return Action::Stay;
                }
                match mouse.kind {
                    MouseEventKind::ScrollUp => start.saturating_sub(WHEEL_ROWS),
                    MouseEventKind::ScrollDown => start + WHEEL_ROWS,
                    MouseEventKind::Down(MouseButton::Left) => {
                        let point = Position::new(mouse.column, mouse.row);
                        let controls = self.controls.get_mut();
                        if controls.close.contains(point) || !controls.area.contains(point) {
                            return Action::Close;
                        }
                        if !writing {
                            if controls.copy.contains(point) {
                                return Action::Copy;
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
                        return Action::Stay;
                    }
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

        if body.height >= 5 {
            let edition = truncate(&self.edition, usize::from(body.width));
            frame.render_widget(Line::styled(edition, theme::muted()), body);
            body.y += 1;
            body.height -= 1;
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
        let switch = controls.format.is_empty() && !matches!(self.copy, CopyState::Writing);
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
        if matches!(self.copy, CopyState::Writing) {
            let close = theme::shortcuts(&[("Esc", "Back")]);
            if close.width() <= usize::from(footer.width) {
                controls.close = Rect {
                    width: close.width() as u16,
                    ..footer
                };
                frame.render_widget(close, controls.close);
            }
            return;
        }
        let copy = theme::dialog_keys(&[("Enter", label)], true);
        let close = theme::keycap_action("Esc", "Back", theme::dialog());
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
        if format.width() <= usize::from(footer.right().saturating_sub(x)) {
            controls.format = Rect::new(x, footer.y, format.width() as u16, footer.height);
            frame.render_widget(format, controls.format);
        }
    }
}

#[test]
fn dialog_copy_states() {
    let mut dialog = Dialog::new(&super::dialog_tests::paper());
    for state in [
        CopyState::Writing,
        CopyState::Busy,
        CopyState::Copied,
        CopyState::Failed,
    ] {
        dialog.copy = state;
        super::dialog_tests::assert_dialog("Cite paper", "Esc", |frame| dialog.draw(frame));
    }
}

#[test]
fn dialog_compact_citation_keeps_the_active_format_visible() {
    use ratatui::{Terminal, backend::TestBackend};

    let mut dialog = Dialog::new(&super::dialog_tests::paper());
    dialog.select(3);
    for (width, height, name) in [
        (26, 10, "Chicago author-date"),
        (12, 10, "Chicago"),
        (26, 5, "Chicago"),
        (66, 4, "Chicago"),
    ] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| dialog.draw(frame)).unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains(name), "{screen}");
        assert!(
            !screen.contains("Tab  Form") || screen.contains("Tab  Format"),
            "{screen}"
        );
        assert!(!dialog.controls.borrow().format.is_empty());
    }

    let mut terminal = Terminal::new(TestBackend::new(8, 10)).unwrap();
    terminal.draw(|frame| dialog.draw(frame)).unwrap();
    dialog.handle(Event::Key(KeyCode::Tab.into()));
    assert_eq!(dialog.selected, 3);

    let mut terminal = Terminal::new(TestBackend::new(26, 10)).unwrap();
    terminal.draw(|frame| dialog.draw(frame)).unwrap();
    dialog.handle(Event::Key(KeyCode::Tab.into()));
    assert_eq!(dialog.selected, 0);
}
