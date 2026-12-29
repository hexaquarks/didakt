use std::ops::Range;

use pulldown_cmark::{Alignment, Event, Tag, TagEnd};
use ratatui::{style::Style, text::Line};

use super::{Presentation, Renderer, styled_row};
use crate::{math, theme};

const SEPARATOR: &str = " | ";

impl<'a> Renderer<'a> {
    pub(super) fn chat_table(
        &mut self,
        alignments: &[Alignment],
        events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
    ) {
        // Measure the actual labels, including rendered formulas and wide glyphs.
        let mut widths = vec![0; alignments.len()];
        let mut rows = Vec::new();
        let mut row = Vec::new();

        while let Some((event, _)) = events.next() {
            match event {
                Event::Start(Tag::TableCell) => {
                    let cell = self.chat_cell(events);
                    let width = &mut widths[row.len()];
                    *width = (*width).max(cell.width());
                    row.push(cell);
                }
                Event::End(TagEnd::TableRow | TagEnd::TableHead) => {
                    rows.push(std::mem::take(&mut row));
                }
                Event::End(TagEnd::Table) => break,
                _ => {}
            }
        }

        // At small widths keep the plain, wrappable rows without padding.
        let separators = alignments.len().saturating_sub(1) * SEPARATOR.len();
        let fits = widths.iter().sum::<usize>() + separators <= self.width;
        for (index, cells) in rows.into_iter().enumerate() {
            if index == 0 {
                self.push_style(Style::new().bold());
            }

            for (column, cell) in cells.into_iter().enumerate() {
                if column > 0 {
                    self.write_styled(SEPARATOR, theme::muted());
                }

                let extra = if fits {
                    widths[column] - cell.width()
                } else {
                    0
                };
                let before = match alignments[column] {
                    Alignment::Right => extra,
                    Alignment::Center => extra / 2,
                    Alignment::None | Alignment::Left => 0,
                };

                self.write(&" ".repeat(before));
                for span in cell.spans {
                    self.write_styled(&span.content, span.style);
                }
                if column + 1 < widths.len() {
                    self.write(&" ".repeat(extra - before));
                }
            }

            if index == 0 {
                self.style_stack.pop();
            }
            self.pending_breaks = 1;
        }

        self.space_after_block();
    }

    fn chat_cell(
        &self,
        events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
    ) -> Line<'static> {
        let mut cell = Self {
            source: self.source,
            width: self.width,
            presentation: Presentation::Chat,
            ..Self::default()
        };
        for (event, range) in events {
            match event {
                Event::End(TagEnd::TableCell) => break,
                // A multi-row equation cannot fit inside a single table record.
                Event::DisplayMath(body) => cell.write_math(&body, math::MathMode::Inline, range),
                _ => cell.render(event, range),
            }
        }

        let cell = cell.finish();
        styled_row(&cell.text, &cell.styles, 0, cell.text.len(), self.width)
    }
}
