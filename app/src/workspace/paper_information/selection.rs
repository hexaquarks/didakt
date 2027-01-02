use std::{
    cell::Cell,
    ops::Range,
    time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Position;
use unicode_segmentation::UnicodeSegmentation;

use super::{Dialog, layout::Layout};

pub(super) const CLICK_INTERVAL: Duration = Duration::from_millis(450);
const SCROLL_INTERVAL: Duration = Duration::from_millis(65);

#[derive(Default)]
pub(in crate::workspace) struct Selection {
    anchor: usize,
    cursor: usize,
    pub active: bool,
    pub drag: Option<Position>,
    clicked: Option<(usize, Instant, u8)>,
    last_scroll: Option<Instant>,
    prefix: bool,
    pub(in crate::workspace) prefix_key: crate::workspace::keybindings::PrefixKey,
}

impl Selection {
    pub fn range(&self, layout: &Layout) -> Option<Range<usize>> {
        if !self.active {
            return None;
        }
        let first = self.anchor.min(self.cursor);
        let last = self.anchor.max(self.cursor);
        let start = layout.glyphs.partition_point(|g| g.bytes.start < first);
        let end = layout.glyphs.partition_point(|g| g.bytes.start <= last);
        (start < end).then_some(start..end)
    }

    pub fn cursor_row(&self, layout: &Layout) -> Option<usize> {
        let range = self.range(layout)?;
        let index = if self.cursor >= self.anchor {
            range.end - 1
        } else {
            range.start
        };
        Some(layout.glyphs[index].row)
    }

    pub fn text(&self, layout: &Layout) -> Option<String> {
        let range = self.range(layout)?;
        let start = layout.glyphs[range.start].bytes.start;
        let end = layout.glyphs[range.end - 1].bytes.end;
        let text = &layout.text[start..end];
        (!text.trim().is_empty()).then(|| text.to_owned())
    }

    pub fn press(&mut self, layout: &Layout, index: usize, point: Position) {
        let byte = layout.glyphs[index].bytes.start;
        let count = match self.clicked {
            Some((previous, time, count))
                if byte == previous && time.elapsed() <= CLICK_INTERVAL =>
            {
                count % 3 + 1
            }
            _ => 1,
        };
        self.clicked = Some((byte, Instant::now(), count));
        self.drag = Some(point);
        self.active = count > 1;
        self.anchor = byte;
        self.cursor = byte;
        self.prefix = false;
        if count == 2 {
            if let Some((start, word)) = layout
                .text
                .split_word_bound_indices()
                .find(|(start, word)| (*start..*start + word.len()).contains(&byte))
            {
                self.active = !word.trim().is_empty();
                self.anchor = start;
                self.cursor = start + word.len() - 1;
            }
        } else if count == 3 {
            self.anchor = layout.text[..byte].rfind('\n').map_or(0, |i| i + 1);
            self.cursor = byte
                + layout.text[byte..]
                    .find('\n')
                    .unwrap_or(layout.text.len() - byte)
                - 1;
        }
    }

    pub fn extend(&mut self, layout: &Layout, point: Position, start: usize) {
        if self.clicked.is_some_and(|(_, _, count)| count > 1) {
            return;
        }
        if let Some(index) = layout.hit(point, start, true) {
            self.cursor = layout.glyphs[index].bytes.start;
            self.active = self.cursor != self.anchor;
            if self.active {
                self.clicked = None;
            }
        }
    }

    pub(in crate::workspace) fn arm_prefix(&mut self, key: KeyEvent) -> bool {
        let dismiss = key.code == KeyCode::Esc && key.modifiers.is_empty();
        if self.prefix || dismiss || !self.prefix_key.matches(key) {
            return false;
        }

        self.prefix = true;
        true
    }

    pub fn step(&mut self, layout: &Layout, key: KeyEvent, start: usize) -> Option<usize> {
        let begin = self.prefix && key.modifiers.is_empty() && key.code == KeyCode::Char('v');
        self.prefix = false;
        let extend = key.modifiers == KeyModifiers::SHIFT;
        if !(begin || extend || self.active && key.modifiers.is_empty()) {
            return None;
        }
        let glyphs = &layout.glyphs;
        let index = if self.active {
            glyphs
                .partition_point(|g| g.bytes.end <= self.cursor)
                .min(glyphs.len().saturating_sub(1))
        } else {
            glyphs.iter().position(|g| g.row >= start)?
        };
        let current = glyphs.get(index)?;
        let next = if begin {
            index
        } else {
            match key.code {
                KeyCode::Left => index.saturating_sub(1),
                KeyCode::Right => (index + 1).min(glyphs.len() - 1),
                KeyCode::Up | KeyCode::Down => {
                    let forward = key.code == KeyCode::Down;
                    let column = layout.divider_x();
                    let same_column =
                        |x| column.is_none_or(|split| (x < split) == (current.x < split));
                    glyphs
                        .iter()
                        .enumerate()
                        .filter(|(_, g)| {
                            same_column(g.x)
                                && if forward {
                                    g.row > current.row
                                } else {
                                    g.row < current.row
                                }
                        })
                        .min_by_key(|(_, g)| (g.row.abs_diff(current.row), g.x.abs_diff(current.x)))
                        .map_or(index, |(i, _)| i)
                }
                KeyCode::Home => 0,
                KeyCode::End => glyphs.len() - 1,
                _ => return None,
            }
        };
        if !self.active {
            self.anchor = current.bytes.start;
        }
        self.active = true;
        self.cursor = glyphs[next].bytes.start;
        if !extend {
            self.anchor = self.cursor;
        }
        Some(glyphs[next].row)
    }

    pub fn scroll_drag(
        &mut self,
        layout: &Layout,
        scroll: &Cell<usize>,
        limit: usize,
        now: Instant,
    ) -> bool {
        let Some(point) = self.drag else {
            return false;
        };
        let start = scroll.get();
        let next = if point.y < layout.area.y {
            start.saturating_sub(1)
        } else if point.y >= layout.area.bottom() {
            (start + 1).min(limit)
        } else {
            return false;
        };
        if start == next
            || self
                .last_scroll
                .is_some_and(|time| now.duration_since(time) < SCROLL_INTERVAL)
        {
            return false;
        }
        scroll.set(next);
        self.last_scroll = Some(now);
        self.extend(layout, point, next);
        true
    }
}

impl Dialog {
    pub(in crate::workspace) fn scroll_drag(&mut self, now: Instant) -> bool {
        self.selection
            .scroll_drag(self.layout.get_mut(), &self.scroll, self.limit.get(), now)
    }

    pub(super) fn move_selection(&mut self, key: KeyEvent) -> bool {
        let start = self.scroll.get();
        let Some(row) = self.selection.step(self.layout.get_mut(), key, start) else {
            return false;
        };
        let page = self.page.get().max(1);
        self.scroll.set(
            start
                .min(row)
                .max((row + 1).saturating_sub(page))
                .min(self.limit.get()),
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{page_graphics::PageGraphics, workspace::dialog_tests::paper};
    use crossterm::event::{Event, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend};

    fn draw(dialog: &Dialog, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| dialog.draw(frame, None)).unwrap();
        terminal.backend().to_string()
    }

    fn click(point: Position, kind: MouseEventKind) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column: point.x,
            row: point.y,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn link_dialog() -> Dialog {
        let mut paper = paper();
        paper.title = "Link test".into();
        paper.summary = "An abstract".into();
        paper.publication = Some(Box::new(crate::paper::Publication {
            doi: Some("10.1234/long-reference-wrapping-onto-another-line".into()),
            ..Default::default()
        }));
        let dialog = Dialog::with_availability(&paper, "PDF available");
        draw(&dialog, 144, 43);
        dialog
    }

    fn position(dialog: &Dialog, text: &str) -> Position {
        let layout = dialog.layout.borrow();
        let offset = layout.text.find(text).unwrap();
        let glyph = layout
            .glyphs
            .iter()
            .find(|glyph| glyph.bytes.start == offset)
            .unwrap();
        Position::new(layout.area.x + glyph.x, layout.area.y + glyph.row as u16)
    }

    fn tap(dialog: &mut Dialog, graphics: &mut PageGraphics, point: Position) {
        dialog.handle(
            click(point, MouseEventKind::Down(MouseButton::Left)),
            graphics,
        );
        dialog.handle(
            click(point, MouseEventKind::Up(MouseButton::Left)),
            graphics,
        );
    }

    #[test]
    fn source_and_wrapped_doi_open_only_on_a_completed_click() {
        let mut dialog = link_dialog();
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        let source = position(&dialog, "2611.34934");
        let doi = position(&dialog, "another-line");
        tap(&mut dialog, &mut graphics, source);
        assert!(dialog.opened.is_none());
        assert!(dialog.poll(Instant::now() + CLICK_INTERVAL));
        assert_eq!(dialog.opened.take(), Some(dialog.paper.id.source_url()));

        tap(&mut dialog, &mut graphics, doi);
        assert!(dialog.poll(Instant::now() + CLICK_INTERVAL));
        assert_eq!(
            dialog.opened.take().as_deref(),
            Some("https://doi.org/10.1234/long-reference-wrapping-onto-another-line")
        );
        assert!(graphics.take_clipboard_writes().is_empty());
    }

    #[test]
    fn tab_reveals_links_and_enter_opens_or_copies_the_selection() {
        let mut dialog = link_dialog();
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        let enter = Event::Key(KeyCode::Enter.into());

        for (key, expected) in [
            (KeyCode::Tab, dialog.paper.id.source_url()),
            (KeyCode::BackTab, dialog.doi_link.clone().unwrap()),
        ] {
            dialog.handle(Event::Key(key.into()), &mut graphics);
            let visible = draw(&dialog, 48, 12);
            assert!(visible.contains(if key == KeyCode::Tab {
                "2611.34934"
            } else {
                "10.1234"
            }));
            dialog.handle(enter.clone(), &mut graphics);
            assert!(dialog.poll(Instant::now()));
            assert_eq!(dialog.opened.take(), Some(expected));
        }

        let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
        dialog.handle(Event::Key(select), &mut graphics);
        dialog.handle(enter, &mut graphics);
        assert_eq!(graphics.take_clipboard_writes().len(), 1);
        assert!(!dialog.poll(Instant::now()));
    }

    #[test]
    fn selecting_or_cancelling_a_link_never_opens_it() {
        let mut dialog = link_dialog();
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        dialog.auto_copy = true;
        let source = position(&dialog, "2611.34934");
        let doi = position(&dialog, "long-reference");
        tap(&mut dialog, &mut graphics, source);
        dialog.cancel_drag();
        assert!(!dialog.poll(Instant::now() + CLICK_INTERVAL));

        tap(&mut dialog, &mut graphics, doi);
        tap(&mut dialog, &mut graphics, doi);
        assert!(!dialog.poll(Instant::now() + CLICK_INTERVAL));
        assert_eq!(graphics.take_clipboard_writes(), ["long"]);

        let end = position(&dialog, "34934");
        dialog.handle(
            click(source, MouseEventKind::Down(MouseButton::Left)),
            &mut graphics,
        );
        dialog.handle(
            click(end, MouseEventKind::Drag(MouseButton::Left)),
            &mut graphics,
        );
        dialog.handle(
            click(end, MouseEventKind::Up(MouseButton::Left)),
            &mut graphics,
        );
        assert_eq!(graphics.take_clipboard_writes(), ["2611.3"]);
        assert!(!dialog.poll(Instant::now() + CLICK_INTERVAL));
        assert!(dialog.opened.is_none());
    }

    #[test]
    fn wrapped_selection_survives_resize_and_copies_logical_text() {
        let mut paper = paper();
        paper.summary =
            "Zoë 調査 e\u{301} and some text that wraps across multiple rows. ".repeat(4);
        paper.categories = vec!["topic:T11386".into()];
        let mut dialog = Dialog::with_availability(&paper, "No readable PDF");
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        let screen = draw(&dialog, 144, 43);
        assert!(
            screen.contains("Bee Products Chemical Analysis"),
            "{screen}"
        );
        assert!(!screen.contains("topic:T11386"));

        let layout = dialog.layout.get_mut();
        let start = layout.text.find("Zoë").unwrap();
        let end = start + paper.summary.trim_end().len() - 1;
        let point = |offset| {
            let glyph = layout
                .glyphs
                .iter()
                .find(|g| g.bytes.start == offset)
                .unwrap();
            Position::new(layout.area.x + glyph.x, layout.area.y + glyph.row as u16)
        };
        let first = point(start);
        let last = point(end);
        dialog.handle(
            click(last, MouseEventKind::Down(MouseButton::Left)),
            &mut graphics,
        );
        dialog.handle(
            click(first, MouseEventKind::Drag(MouseButton::Left)),
            &mut graphics,
        );
        dialog.handle(
            click(first, MouseEventKind::Up(MouseButton::Left)),
            &mut graphics,
        );
        assert!(graphics.take_clipboard_writes().is_empty());

        draw(&dialog, 58, 18);
        dialog.handle(Event::Key(KeyCode::Enter.into()), &mut graphics);
        assert_eq!(graphics.take_clipboard_writes(), [paper.summary.trim_end()]);
        assert!(!dialog.handle(Event::Key(KeyCode::Esc.into()), &mut graphics));
        assert!(dialog.handle(Event::Key(KeyCode::Esc.into()), &mut graphics));
    }

    #[test]
    fn clearing_a_selection_never_copies_text_moved_by_the_footer() {
        let mut paper = paper();
        paper.publication = Some(Box::new(crate::paper::Publication {
            doi: Some("10.1234/test".into()),
            ..Default::default()
        }));
        let mut dialog = Dialog::with_availability(&paper, "No readable PDF");
        dialog.auto_copy = true;
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();

        draw(&dialog, 58, 18);
        let select = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
        dialog.handle(Event::Key(select), &mut graphics);
        draw(&dialog, 58, 18);
        dialog.scroll.set(dialog.limit.get());
        draw(&dialog, 58, 18);
        let area = dialog.layout.get_mut().area;
        let point = Position::new(area.x, area.y + 1);
        dialog.handle(
            click(point, MouseEventKind::Down(MouseButton::Left)),
            &mut graphics,
        );
        assert!(dialog.selection.drag.is_some());

        let before = dialog.scroll.get();
        draw(&dialog, 58, 18);
        assert!(dialog.scroll.get() < before);
        dialog.handle(
            click(point, MouseEventKind::Up(MouseButton::Left)),
            &mut graphics,
        );
        assert!(!dialog.selection.active);
        assert!(graphics.take_clipboard_writes().is_empty());
    }

    #[test]
    fn double_click_skips_whitespace_and_copies_the_next_word() {
        let mut paper = paper();
        paper.title = "one two".into();
        let mut dialog = Dialog::with_availability(&paper, "No readable PDF");
        dialog.auto_copy = true;
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        draw(&dialog, 144, 43);
        let area = dialog.layout.get_mut().area;

        for column in [3, 4] {
            let point = Position::new(area.x + column, area.y);
            for _ in 0..2 {
                dialog.handle(
                    click(point, MouseEventKind::Down(MouseButton::Left)),
                    &mut graphics,
                );
                dialog.handle(
                    click(point, MouseEventKind::Up(MouseButton::Left)),
                    &mut graphics,
                );
            }
        }
        assert_eq!(graphics.take_clipboard_writes(), ["two"]);
    }

    #[test]
    fn losing_focus_stops_edge_scrolling_without_clearing_selection() {
        let mut workspace = crate::workspace::Workspace::default();
        let mut dialog = Dialog::with_availability(&paper(), "No readable PDF");
        draw(&dialog, 80, 22);
        let area = dialog.layout.get_mut().area;
        let first = Position::new(area.x, area.y);
        let edge = Position::new(area.x, area.bottom());
        let mut graphics = PageGraphics::default();
        dialog.handle(
            click(first, MouseEventKind::Down(MouseButton::Left)),
            &mut graphics,
        );
        dialog.handle(
            click(edge, MouseEventKind::Drag(MouseButton::Left)),
            &mut graphics,
        );
        assert!(dialog.scroll_drag(Instant::now()));

        workspace.paper_information = Some(dialog);
        workspace.cancel_pending_input();
        let dialog = workspace.paper_information.as_mut().unwrap();
        assert!(!dialog.scroll_drag(Instant::now() + SCROLL_INTERVAL));
        assert!(dialog.selection.active);
    }

    #[test]
    fn multiple_clicks_copy_a_word_then_the_wrapped_paragraph() {
        let mut paper = paper();
        paper.title = "Study".into();
        paper.summary = "An abstract with several lines of text. ".repeat(6);
        let mut dialog = Dialog::with_availability(&paper, "No readable PDF");
        dialog.auto_copy = true;
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        draw(&dialog, 144, 43);
        let layout = dialog.layout.get_mut();
        let offset = layout.text.find("abstract").unwrap();
        let glyph = layout
            .glyphs
            .iter()
            .find(|g| g.bytes.start == offset)
            .unwrap();
        let point = Position::new(layout.area.x + glyph.x, layout.area.y + glyph.row as u16);

        for _ in 0..3 {
            dialog.handle(
                click(point, MouseEventKind::Down(MouseButton::Left)),
                &mut graphics,
            );
            dialog.handle(
                click(point, MouseEventKind::Up(MouseButton::Left)),
                &mut graphics,
            );
        }
        assert_eq!(
            graphics.take_clipboard_writes(),
            ["abstract", paper.summary.trim_end()]
        );
    }

    #[test]
    fn edge_drag_scrolls_the_abstract_and_keeps_the_reference_hit_map() {
        let mut paper = paper();
        paper.title = "Study".into();
        paper.summary = "An abstract with several lines of text. ".repeat(140);
        paper.categories = vec!["topic:T11386".into()];
        let mut dialog = Dialog::with_availability(&paper, "PDF available");
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        draw(&dialog, 144, 43);

        let layout = dialog.layout.get_mut();
        let offset = layout.text.find("An abstract").unwrap();
        let glyph = layout
            .glyphs
            .iter()
            .find(|g| g.bytes.start == offset)
            .unwrap();
        let point = Position::new(layout.area.x + glyph.x, layout.area.y + glyph.row as u16);
        let edge = Position::new(point.x, layout.area.bottom());
        dialog.handle(
            click(point, MouseEventKind::Down(MouseButton::Left)),
            &mut graphics,
        );
        dialog.handle(
            click(edge, MouseEventKind::Drag(MouseButton::Left)),
            &mut graphics,
        );
        let now = Instant::now();
        for tick in 0..12 {
            assert!(dialog.scroll_drag(now + SCROLL_INTERVAL * tick));
        }
        let screen = draw(&dialog, 144, 43);
        assert!(screen.contains("Bee Products Chemical Analysis"));
        dialog.handle(
            click(edge, MouseEventKind::Up(MouseButton::Left)),
            &mut graphics,
        );
        assert!(!dialog.scroll_drag(now + Duration::from_secs(2)));
        dialog.handle(Event::Key(KeyCode::Enter.into()), &mut graphics);
        let copies = graphics.take_clipboard_writes();
        assert_eq!(copies.len(), 1);
        assert!(copies[0].len() > 2000);
        assert!(paper.summary.starts_with(&copies[0]));

        let layout = dialog.layout.get_mut();
        let start = layout.text.find("Bee Products").unwrap();
        let index = layout
            .glyphs
            .iter()
            .position(|g| g.bytes.start == start)
            .unwrap();
        let target = Position::new(layout.area.x + layout.glyphs[index].x, layout.area.y + 4);
        assert_eq!(layout.hit(target, dialog.scroll.get(), false), Some(index));
    }

    #[test]
    fn keyboard_crosses_viewport_and_copies_without_sidebar_interleaving() {
        let mut paper = paper();
        paper.summary = "Long abstract with hard breaks.\n".repeat(40);
        let mut dialog = Dialog::with_availability(&paper, "PDF available");
        let mut graphics = PageGraphics::default();
        graphics.hold_clipboard_writes();
        draw(&dialog, 144, 43);
        for key in [
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
            KeyCode::Char('v').into(),
            KeyEvent::new(KeyCode::End, KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            dialog.handle(Event::Key(key), &mut graphics);
        }
        let copies = graphics.take_clipboard_writes();
        assert_eq!(copies.len(), 1);
        assert!(copies[0].contains(paper.summary.trim_end()));
        assert!(!copies[0].contains("│"));
    }
}
