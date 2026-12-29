use std::ops::Range;

use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Position, Rect},
    style::Style,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme;

use super::Dialog;

const SIDEBAR_WIDTH: u16 = 34;
const COLUMN_GAP: u16 = 5;
const MIN_READING_WIDTH: u16 = 55;
const MAX_READING_WIDTH: u16 = 76;
const MIN_INLINE_VALUE: u16 = 16;
const HEADER_GAP: u16 = 3;

#[derive(Default)]
pub(in crate::workspace) struct Layout {
    pub area: Rect,
    pub bounds: Rect,
    sidebar_end: usize,
    pub text: String,
    pub height: usize,
    pub glyphs: Vec<Glyph>,
    divider: Option<(u16, usize)>,
    rule: Option<usize>,
    pub links: Vec<(Range<usize>, String)>,
    labels: Vec<(u16, usize, String)>,
}

pub(in crate::workspace) struct Glyph {
    pub bytes: Range<usize>,
    pub x: u16,
    pub row: usize,
    pub width: u16,
    pub style: Style,
}

impl Layout {
    pub fn divider_x(&self) -> Option<u16> {
        self.divider.map(|(x, _)| x)
    }

    pub fn new(dialog: &Dialog, width: u16, compact: bool) -> Self {
        let mut layout = Self::default();
        let width = width.max(1);
        let normal = theme::dialog();
        let status_width = dialog.availability.cell_width();
        let beside = width >= status_width + HEADER_GAP
            && dialog.title.cell_width() <= width - status_width - HEADER_GAP;
        let mut row = layout.add(&dialog.title, 0, 0, width, normal.bold());
        row = layout.add(&dialog.authors, 0, row, width, normal.fg(theme::TEAL));
        if beside {
            layout.add(
                &dialog.availability,
                width - status_width,
                0,
                status_width,
                normal.fg(theme::MUTED),
            );
        } else {
            row = layout.add(&dialog.availability, 0, row, width, normal.fg(theme::MUTED));
        }

        let has_abstract = !dialog.summary.is_empty();
        let split = has_abstract
            && !dialog.details.is_empty()
            && width >= MIN_READING_WIDTH + COLUMN_GAP + SIDEBAR_WIDTH;
        if has_abstract || !dialog.details.is_empty() {
            layout.rule = Some(row + usize::from(!compact));
            row += if compact { 1 } else { 3 };
        }
        let mut details_row = row;
        let mut details_x = 0;
        if split {
            details_x = width - SIDEBAR_WIDTH;
            layout.divider = Some((details_x - 3, row));
        }
        if has_abstract {
            let measure = if split {
                details_x - COLUMN_GAP
            } else {
                width.min(MAX_READING_WIDTH)
            };
            layout.labels.push((0, row, "Abstract".into()));
            row += 2;
            for paragraph in dialog.summary.split('\n') {
                row = layout.add(paragraph, 0, row, measure, normal) + 1;
            }
            if !split {
                details_row = row;
            }
        }

        for detail in &dialog.details {
            let label = &detail.label;
            let value = &detail.value;
            let first = layout.glyphs.len();
            let style = if detail.link.is_some() {
                normal.fg(theme::TEAL).underlined()
            } else {
                normal
            };
            if compact || !split {
                let remaining = (width - details_x).saturating_sub(label.cell_width() + 2);
                let inline =
                    remaining >= MIN_INLINE_VALUE && (!split || value.cell_width() <= remaining);
                layout.labels.push((details_x, details_row, label.clone()));
                let offset = if inline { label.cell_width() + 2 } else { 0 };
                details_row += usize::from(!inline);
                details_row = layout.add(
                    value,
                    details_x + offset,
                    details_row,
                    width - details_x - offset,
                    style,
                );
            } else {
                layout.labels.push((details_x, details_row, label.clone()));
                details_row =
                    layout.add(value, details_x, details_row + 1, SIDEBAR_WIDTH, style) + 1;
            }
            if let Some(url) = &detail.link
                && first < layout.glyphs.len()
            {
                layout.links.push((first..layout.glyphs.len(), url.clone()));
            }
        }
        layout.sidebar_end = details_row;
        layout.height = row.max(details_row);
        layout
    }

    // Byte ranges point into one logical document. Soft wraps never enter the clipboard.
    fn add(&mut self, value: &str, left: u16, row: usize, width: u16, style: Style) -> usize {
        self.add_wrapped(value, left, row, width, style, 0)
    }

    pub fn add_wrapped(
        &mut self,
        value: &str,
        left: u16,
        mut row: usize,
        width: u16,
        style: Style,
        indent: u16,
    ) -> usize {
        if value.is_empty() {
            return row;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        let base = self.text.len();
        self.text.push_str(value);
        let mut margin = left;
        let mut x = left;
        let mut offset = base;
        for word in value.split_inclusive(char::is_whitespace) {
            // Keep closing punctuation with its word, even at the right margin.
            if x > margin && word.trim_end().cell_width() > width - (x - left) {
                row += 1;
                margin = left + indent;
                x = margin;
            }
            for (index, cluster) in word.grapheme_indices(true) {
                let size = cluster.cell_width();
                if size == 0 || size > width {
                    continue;
                }
                if x - left + size > width {
                    if cluster.trim().is_empty() {
                        continue;
                    }
                    if x > margin {
                        row += 1;
                    }
                    // A wide grapheme can need the entire row in a narrow preview.
                    margin = left + indent.min(width - size);
                    x = margin;
                }
                let start = offset + index;
                self.glyphs.push(Glyph {
                    bytes: start..start + cluster.len(),
                    x,
                    row,
                    width: size,
                    style,
                });
                x += size;
            }
            offset += word.len();
        }
        row + 1
    }

    // Once the header scrolls away, keep short references beside the longer abstract.
    fn offset(&self, x: u16, row: usize, start: usize) -> usize {
        if let Some((split, top)) = self.divider
            && x > split
            && row >= top
        {
            let last = self
                .sidebar_end
                .saturating_sub(usize::from(self.area.height));
            return start.min(top.max(last));
        }
        start
    }

    pub fn draw(
        &self,
        frame: &mut Frame,
        start: usize,
        selected: Option<Range<usize>>,
        focused: Option<usize>,
    ) {
        let area = self.area;
        if area.is_empty() {
            return;
        }
        let buffer = frame.buffer_mut();
        let visible = start..start + usize::from(area.height);
        let y = |row: usize| area.y + (row - start) as u16;
        let rule = theme::dialog().fg(theme::DIVIDER);
        if let Some(row) = self.rule.filter(|row| visible.contains(row)) {
            buffer.set_string(area.x, y(row), "─".repeat(area.width as usize), rule);
        }
        if let Some((x, first)) = self.divider {
            for row in first.max(start)..visible.end {
                buffer.set_string(area.x + x, y(row), "│", rule);
            }
        }
        for (x, row, label) in &self.labels {
            let offset = self.offset(*x, *row, start);
            if let Some(line) = row
                .checked_sub(offset)
                .filter(|line| *line < usize::from(area.height))
            {
                buffer.set_stringn(
                    area.x + x,
                    area.y + line as u16,
                    label,
                    usize::from(area.width.saturating_sub(*x)),
                    theme::dialog().fg(theme::ACCENT).bold(),
                );
            }
        }
        let link = focused.and_then(|index| self.links.get(index));
        for (index, glyph) in self.glyphs.iter().enumerate() {
            let offset = self.offset(glyph.x, glyph.row, start);
            if let Some(line) = glyph
                .row
                .checked_sub(offset)
                .filter(|line| *line < usize::from(area.height))
                && glyph.x + glyph.width <= area.width
            {
                let mut style = glyph.style;
                if link.is_some_and(|(range, _)| range.contains(&index)) {
                    style = style.patch(theme::selected_control(theme::TEXT));
                }
                if selected
                    .as_ref()
                    .is_some_and(|range| range.contains(&index))
                {
                    style = style.patch(theme::text_selection());
                }
                buffer.set_string(
                    area.x + glyph.x,
                    area.y + line as u16,
                    &self.text[glyph.bytes.clone()],
                    style,
                );
            }
        }
    }

    pub fn link_at(&self, index: usize) -> Option<&str> {
        self.links
            .iter()
            .find(|(range, _)| range.contains(&index))
            .map(|(_, url)| url.as_str())
    }

    pub fn hit(&self, point: Position, start: usize, nearest: bool) -> Option<usize> {
        if self.area.is_empty() || (!nearest && !self.area.contains(point)) {
            return None;
        }
        let x = point.x.saturating_sub(self.area.x);
        let line = usize::from(
            point
                .y
                .saturating_sub(self.area.y)
                .min(self.area.height - 1),
        );
        let row = start + line;
        let sidebar = self
            .divider
            .is_some_and(|(split, top)| x > split && row >= top);
        let target = self.offset(x, row, start) + line;

        self.glyphs
            .iter()
            .enumerate()
            .filter(|(_, glyph)| {
                let in_sidebar = self
                    .divider
                    .is_some_and(|(split, top)| glyph.x > split && glyph.row >= top);
                if sidebar != in_sidebar {
                    return false;
                }
                nearest || (glyph.row == target && (glyph.x..glyph.x + glyph.width).contains(&x))
            })
            .min_by_key(|(_, glyph)| (target.abs_diff(glyph.row), x.abs_diff(glyph.x)))
            .map(|(index, _)| index)
    }
}
