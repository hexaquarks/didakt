use std::ops::Range;

use ratatui::{Frame, buffer::CellWidth, layout::Rect, style::Style, text::Line};
use ratatui_textarea::TextArea;
use unicode_segmentation::UnicodeSegmentation;

use crate::{markdown::StyledText, theme, workspace::text::byte_at};

use super::vim::Selection;

const NUMBER_GAP: u16 = 1;
const MIN_TEXT_COLUMNS: u16 = 4;

pub(super) struct Gutter {
    numbers: Rect,
    pub(super) text: Rect,
}

impl Gutter {
    pub(super) fn new(area: Rect, lines: usize, numbered: bool) -> Self {
        let digits = lines.to_string().len() as u16;
        let width = if numbered && area.width >= digits + NUMBER_GAP + MIN_TEXT_COLUMNS {
            digits + NUMBER_GAP
        } else {
            0
        };

        let numbers = Rect::new(area.x, area.y, width, area.height);
        let text = Rect::new(numbers.right(), area.y, area.width - width, area.height);

        Self { numbers, text }
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        visible: Rect,
        source_line: usize,
        skipped: usize,
        active: bool,
    ) {
        if self.numbers.width == 0 {
            return;
        }

        let number = Rect::new(
            self.numbers.x,
            visible.y,
            self.numbers.width,
            visible.height,
        );
        if active {
            frame
                .buffer_mut()
                .set_style(number, Style::new().bg(theme::ELEVATED));
        }
        if skipped != 0 {
            return;
        }

        let style = if active {
            theme::focus_rail(true).bold()
        } else {
            theme::muted()
        };
        let label = Line::styled((source_line + 1).to_string(), style).right_aligned();
        let digits = Rect::new(number.x, number.y, number.width - NUMBER_GAP, 1);
        frame.render_widget(label, digits);
    }
}

pub(super) fn highlight(
    frame: &mut Frame,
    area: Rect,
    raw: &TextArea<'_>,
    active: bool,
    selected: Option<&Selection>,
    source_line: usize,
    styles: &[StyledText],
) {
    let columns =
        selected.and_then(|selection| selection.row_columns(source_line, &raw.lines()[0]));
    let whole_line = matches!(selected, Some(Selection::Lines(_)));
    let top = usize::from(raw.scroll_offset().0);
    let buffer = frame.buffer_mut();

    for y in area.top()..area.bottom() {
        let row = top + usize::from(y - area.y);
        let selection = columns
            .as_ref()
            .map(|range| selected_cells(raw, row, area.width, range));

        for x in area.left()..area.right() {
            let cell = &mut buffer[(x, y)];
            let in_range = whole_line
                || selection
                    .as_ref()
                    .is_some_and(|cells| cells.contains(&(x - area.x)));

            if cell.bg == theme::FOCUS {
                // Shift-Left can put the entire selection under the block caret.
                if in_range {
                    cell.set_style(Style::new().bg(theme::LAVENDER).underlined());
                }
            } else if in_range {
                cell.set_style(theme::text_selection());
            } else if active {
                cell.set_bg(theme::ELEVATED);
            }
        }
    }

    if columns.is_some() && !styles.is_empty() {
        paint_selected_source(frame, area, raw, styles);
    }
}

fn paint_selected_source(frame: &mut Frame, area: Rect, raw: &TextArea<'_>, styles: &[StyledText]) {
    // Markdown uses byte offsets. TextArea uses character indices, including
    // when tabs or wide glyphs occupy several terminal cells.
    let offsets: Vec<_> = raw.lines()[0]
        .char_indices()
        .map(|(byte, _)| byte)
        .collect();
    let column = |byte| offsets.partition_point(|&offset| offset < byte);
    let top = usize::from(raw.scroll_offset().0);
    let buffer = frame.buffer_mut();

    for span in styles {
        let columns = column(span.bytes.start)..column(span.bytes.end);
        for (row, y) in (area.top()..area.bottom()).enumerate() {
            for x in selected_cells(raw, top + row, area.width, &columns) {
                let cell = &mut buffer[(area.x + x, y)];
                if cell.bg == theme::TEXT_SELECTION {
                    cell.set_style(span.style);
                }
            }
        }
    }
}

// Use TextArea's actual wrap boundaries, then measure only the source in
// this row. Inverting individual screen columns loses zero-width accents
// and maps empty padding to the first character of the next row.
pub(super) fn selected_cells(
    raw: &TextArea<'_>,
    row: usize,
    width: u16,
    columns: &Range<usize>,
) -> Range<u16> {
    let start = raw.screen_to_data(row, 0).1;
    let end = raw.screen_to_data(row, usize::from(width) + 1).1;
    let first = start.max(columns.start);
    let last = end.min(columns.end);
    if first >= last {
        return 0..0;
    }

    let line = &raw.lines()[0];
    let slice = &line[byte_at(line, start)..byte_at(line, end)];
    let tab = u16::from(raw.tab_length()).max(1);
    let mut column = start;
    let mut left = 0;
    let mut right = 0;
    for glyph in slice.graphemes(true) {
        if column >= last {
            break;
        }

        let cells = match glyph {
            "\t" => tab - right % tab,
            _ if glyph.starts_with(char::is_control) => 0,
            _ => glyph.cell_width(),
        };
        right = right.saturating_add(cells).min(width);
        column += glyph.chars().count();
        if column <= first {
            left = right;
        }
    }

    left..right
}
