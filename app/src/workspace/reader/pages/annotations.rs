use std::ops::Range;

use crossterm::event::{KeyCode, MouseEvent};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Stylize},
    text::Line,
};

use crate::{
    page_graphics::{HighlightId, PageGraphics, SavedHighlight},
    pdf::PdfDocument,
    pdf::search::selection::{self, Extraction},
    pdf::search::{Region, selection::Page},
    scrollbar::{ListRows, ListScroll, clamp_selection},
    theme,
    workspace::text::{search_paste, wrapped_excerpt},
};

#[derive(Clone, Default)]
struct Excerpt {
    text: Option<String>,
    lines: Vec<String>,
}

impl Excerpt {
    fn wrap(&mut self, width: usize) {
        let text = match self.text.as_deref() {
            None => "…",
            Some("") => "Text unavailable",
            Some(text) => text,
        };
        self.lines = wrapped_excerpt(text, width, 3);
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
    }
}

#[derive(Default)]
pub(super) struct Annotations {
    marks: Vec<SavedHighlight>,
    excerpts: Vec<Excerpt>,
    job: Option<Extraction>,
    selected: usize,
    scroll: ListScroll,
    area: Rect,
    hits: Vec<(Rect, usize)>,
}

impl Annotations {
    pub(super) fn pending(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        let Some(result) = job.poll() else {
            return false;
        };

        let text = result.ok().and_then(|mut pages| pages.pop());
        self.finish_page(job.pages[0], text.as_ref());
        self.job = None;
        true
    }

    fn finish_page(&mut self, page: usize, text: Option<&Page>) {
        for (mark, entry) in self.marks.iter().zip(&mut self.excerpts) {
            if mark.page == page {
                let value = text.map(|text| excerpt(text, mark.regions()));
                entry.text = Some(value.unwrap_or_default());
                entry.lines.clear();
            }
        }
        self.scroll.reveal_selection();
    }

    fn refresh(&mut self, graphics: &PageGraphics, document: &PdfDocument) {
        if graphics.matches_highlights(&self.marks) {
            return;
        }

        let marks: Vec<_> = graphics
            .saved_highlights()
            .filter(|mark| mark.page <= document.page_count())
            .collect();
        if marks == self.marks {
            return;
        }

        let previous = self.marks.get(self.selected);
        self.selected = previous
            .and_then(|old| marks.iter().position(|mark| mark.id == old.id))
            .unwrap_or_else(|| self.selected.min(marks.len().saturating_sub(1)));
        self.excerpts = vec![Excerpt::default(); marks.len()];
        self.marks = marks;
        self.scroll.reveal_selection();
        self.job = None;
    }

    pub(super) fn cancel_drag(&mut self) {
        self.scroll.cancel_drag();
    }

    pub(super) fn hide(&mut self) {
        self.cancel_drag();
        self.scroll.clear_geometry();
        self.hits.clear();
        self.job = None;
    }

    pub(super) fn selected_id(&self) -> Option<HighlightId> {
        self.marks.get(self.selected).map(|mark| mark.id.clone())
    }

    pub(super) fn key(&mut self, code: KeyCode) -> Option<HighlightId> {
        let last = self.marks.len().checked_sub(1)?;
        self.scroll.reveal_selection();
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.selected = (self.selected + 1).min(last),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = last,
            KeyCode::Enter => return self.selected_id(),
            _ => {}
        }
        None
    }

    pub(super) fn scroll(&mut self, mouse: MouseEvent) -> bool {
        if !self.scroll.scroll_list(mouse, &mut self.selected) {
            return false;
        }

        let window = self.scroll.start()..self.scroll.visible_end(self.marks.len());
        if !window.is_empty() {
            self.selected = clamp_selection(self.selected, &window);
        }
        true
    }

    pub(super) fn click(&mut self, point: Position) -> Option<HighlightId> {
        let &(_, index) = self.hits.iter().find(|(row, _)| row.contains(point))?;
        let mark = self.marks.get(index)?;
        self.selected = index;
        Some(mark.id.clone())
    }

    pub(super) fn hover_rows(&self) -> impl Iterator<Item = Rect> {
        self.hits
            .chunk_by(|left, right| left.1 == right.1)
            .map(|lines| lines[0].0.union(lines[lines.len() - 1].0))
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        graphics: &PageGraphics,
        document: &PdfDocument,
        focused: bool,
        open: bool,
    ) {
        self.refresh(graphics, document);
        if self.marks.is_empty() || area.is_empty() {
            self.hide();
            let message = if graphics.highlights_unreadable() {
                "Cannot load annotations"
            } else {
                "No annotations"
            };
            frame.render_widget(Line::styled(message, theme::muted()).centered(), area);
            return;
        }

        let mut visible = self.draw_rows(frame, area, focused);

        // Extract one visible page at a time.
        if open
            && self.job.is_none()
            && let Some(index) = visible.find(|&i| self.excerpts[i].text.is_none())
        {
            let page = self.marks[index].page;
            match selection::extract(document.path(), page) {
                Ok(job) => self.job = Some(job),
                Err(_) => self.finish_page(page, None),
            }
        }
    }

    fn draw_rows(&mut self, frame: &mut Frame, area: Rect, focused: bool) -> Range<usize> {
        // Reserve the marker, a gap and the scrollbar so newly loaded text
        // cannot change the wrap width when the list starts overflowing.
        let page_digits = self.marks.last().unwrap().page.to_string().len();
        let width = usize::from(area.width).saturating_sub(5 + page_digits);

        if area != self.area {
            self.scroll.reveal_selection();
        }

        for entry in &mut self.excerpts {
            if area.width != self.area.width || entry.lines.is_empty() {
                entry.wrap(width);
            }
        }
        self.area = area;

        let heights = self
            .excerpts
            .iter()
            .map(|entry| entry.lines.len().min(usize::from(area.height)));
        let rows = ListRows::new(heights, area.height);
        let visible = self.scroll.visible(&rows, Some(self.selected));
        let body = rows.body(area);
        self.scroll.draw(frame, area, rows, visible.start, focused);

        self.hits.clear();
        let mut screen = body.rows();
        for index in visible.clone() {
            let mark = &self.marks[index];
            let lines = &self.excerpts[index].lines;
            for (offset, (text, row)) in lines.iter().zip(screen.by_ref()).enumerate() {
                self.hits.push((row, index));
                if focused && index == self.selected {
                    frame
                        .buffer_mut()
                        .set_style(row, theme::selected_control(theme::TEXT));
                }
                frame.render_widget(annotation_line(mark, text), row);
                if offset == 0 {
                    // A line style would also recolor the marker and excerpt.
                    let page = Line::from(mark.page.to_string().fg(theme::ACCENT));
                    frame.render_widget(page.right_aligned(), row);
                }
            }
        }
        visible
    }
}

fn excerpt(page: &Page, lines: &[Region]) -> String {
    // Saved marks contain the union of the glyph boxes on each selected line.
    // Adjacent glyphs can overlap a box without belonging to the selection.
    let mut text = String::new();
    for line in lines {
        let mut glyphs = (0..page.len()).filter(|&index| {
            let glyph = page.region(index);
            glyph.left >= line.left
                && glyph.right <= line.right
                && glyph.top >= line.top
                && glyph.bottom <= line.bottom
        });

        if let Some(first) = glyphs.next() {
            let last = glyphs.next_back().unwrap_or(first);

            // A drag can begin halfway through a word. Restore its prefix
            // for display only, leaving the saved jump geometry intact.
            let first = if text.is_empty() {
                page.word(first).first
            } else {
                first
            };
            text.push_str(page.text(crate::pdf::search::selection::Span { first, last }));
            text.push(' ');
        }
    }

    search_paste(&text)
}

fn annotation_line<'a>(mark: &SavedHighlight, text: &'a str) -> Line<'a> {
    let [r, g, b] = mark.color.rgb();
    let color = Color::Rgb(r, g, b);
    let swatch = if mark.underline {
        "▁".fg(color)
    } else {
        " ".bg(color)
    };
    Line::from(vec![" ".into(), swatch, " ".into(), text.fg(theme::TEXT)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{page_graphics::Ink, paper::PaperId, pdf::search::selection::Span};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn excerpt_recovers_only_the_selected_glyphs_across_lines() {
        let page = Page::parse(
            r#"<page width="100" height="100"><block>
                <line>
                    <char c="(" quad="0 0 11 0 0 10 11 10"/>
                    <char c="É" quad="10 0 20 0 10 10 20 10"/>
                </line>
                <line>
                    <char c="文" quad="0 20 10 20 0 30 10 30"/>
                    <char c="y" quad="9 20 20 20 9 30 20 30"/>
                </line>
            </block></page>"#,
        )
        .unwrap();

        let lines = page.highlights(Span { first: 1, last: 2 });
        assert_eq!(excerpt(&page, &lines), "É 文");
        assert!(excerpt(&Page::default(), &lines).is_empty());
    }

    #[test]
    fn excerpt_restores_the_opening_word_without_adding_previous_words() {
        let page = Page::parse(
            r#"<page width="100" height="100"><block><line>
                <char c="a " quad="0 0 10 0 0 10 10 10"/>
                <char c="kin" quad="10 0 30 0 10 10 30 10"/>
                <char c="ase" quad="30 0 50 0 30 10 50 10"/>
            </line></block></page>"#,
        )
        .unwrap();

        let lines = page.highlights(Span { first: 5, last: 7 });
        assert_eq!(excerpt(&page, &lines), "kinase");
    }

    #[test]
    fn wide_excerpts_keep_the_full_third_line() {
        let word = "a".repeat(45);
        let mut entry = Excerpt {
            text: Some(format!("{word} {word} {word}")),
            ..Default::default()
        };
        entry.wrap(45);
        assert_eq!(entry.lines, [word.clone(), word.clone(), word]);
    }

    #[test]
    fn annotation_lines_keep_their_ink_and_unicode_text() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01235", std::num::NonZeroU32::MIN);
        let mut graphics = PageGraphics::default();
        graphics.open_highlights(Some(directory.path()), &id);
        graphics.save_mark_for_test(1, 0.2);
        let mut mark = graphics.saved_highlights().next().unwrap();

        for ink in Ink::ALL {
            mark.color = ink;
            let [r, g, b] = ink.rgb();
            let color = Some(Color::Rgb(r, g, b));

            mark.underline = false;
            let line = annotation_line(&mark, "文献");
            assert_eq!(line.spans[1].style.bg, color);
            assert_eq!(line.to_string(), "   文献");

            mark.underline = true;
            let line = annotation_line(&mark, "文献");
            assert_eq!(line.spans[1].style.fg, color);
            assert_eq!(line.to_string(), " ▁ 文献");
        }
    }

    #[test]
    fn wrapped_underlines_keep_their_ink_beside_the_page_number() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01235", std::num::NonZeroU32::MIN);
        let mut graphics = PageGraphics::default();
        graphics.open_highlights(Some(directory.path()), &id);
        graphics.save_mark_for_test(8, 0.2);

        let mut list = Annotations {
            marks: graphics.saved_highlights().collect(),
            excerpts: vec![Excerpt::default()],
            ..Default::default()
        };
        list.marks[0].underline = true;
        list.excerpts[0].text = Some("alpha bravo".into());

        let [r, g, b] = list.marks[0].color.rgb();
        let mut terminal = Terminal::new(TestBackend::new(12, 2)).unwrap();
        for focused in [false, true] {
            terminal
                .draw(|frame| {
                    list.draw_rows(frame, frame.area(), focused);
                })
                .unwrap();

            let buffer = terminal.backend().buffer();
            for y in 0..2 {
                assert_eq!(buffer[(1, y)].symbol(), "▁");
                assert_eq!(buffer[(1, y)].fg, Color::Rgb(r, g, b));
                assert_eq!(buffer[(3, y)].fg, theme::TEXT);
            }
            assert_eq!(buffer[(11, 0)].symbol(), "8");
            assert_eq!(buffer[(11, 0)].fg, theme::ACCENT);
        }
    }

    #[test]
    fn wrapped_rows_share_one_target_and_only_crop_on_the_third_line() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2501.01235", std::num::NonZeroU32::MIN);
        let mut graphics = PageGraphics::default();
        graphics.open_highlights(Some(directory.path()), &id);
        graphics.save_mark_for_test(8, 0.2);
        graphics.save_mark_for_test(12, 0.4);

        let mut list = Annotations {
            marks: graphics.saved_highlights().collect(),
            excerpts: vec![Excerpt::default(); 2],
            ..Default::default()
        };
        list.excerpts[0].text = Some("alpha bravo gamma delta".into());
        list.excerpts[1].text = Some("文献".into());

        let mut terminal = Terminal::new(TestBackend::new(32, 4)).unwrap();
        for width in [12, 32] {
            let area = Rect::new(0, 0, width, 4);
            terminal
                .draw(|frame| {
                    list.draw_rows(frame, area, true);
                })
                .unwrap();

            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(width - 1, 0)].symbol(), "8");
            let [r, g, b] = list.marks[0].color.rgb();
            assert_eq!(buffer[(1, 0)].bg, Color::Rgb(r, g, b));

            let second = if width == 12 {
                assert_eq!(list.excerpts[0].lines, ["alpha", "bravo", "gamm…"]);
                3
            } else {
                assert_eq!(list.excerpts[0].lines, ["alpha bravo gamma delta"]);
                1
            };

            let hover_rows: Vec<_> = list.hover_rows().collect();
            assert_eq!(
                hover_rows,
                [
                    Rect::new(0, 0, width, second),
                    Rect::new(0, second, width, 1)
                ]
            );

            let first_id = list.marks[0].id.clone();
            for y in 0..second {
                assert_eq!(list.click(Position::new(3, y)), Some(first_id.clone()));
            }

            assert_eq!(buffer[(3, second)].symbol(), "文");
            assert_eq!(buffer[(width - 2, second)].symbol(), "1");
            assert_eq!(buffer[(width - 1, second)].symbol(), "2");
            let second_id = list.marks[1].id.clone();
            assert_eq!(list.click(Position::new(3, second)), Some(second_id));
        }
    }
}
