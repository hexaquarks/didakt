use std::ops::Range;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
};
use unicode_segmentation::UnicodeSegmentation;

use super::selection::glyph_width;
use super::{EditorInputMode, Preview, PreviewRows, copy_key, theme};

#[derive(Default)]
pub(super) struct Selection {
    pub(super) body: Rect,
    press: Option<usize>,
    range: Option<(usize, usize)>,
}

impl Selection {
    pub(super) fn reset(&mut self) {
        self.range = None;
        self.press = None;
    }

    fn bytes(&self, text: &str) -> Option<Range<usize>> {
        let (anchor, head) = self.range?;
        let last = anchor.max(head);
        let glyph = text.get(last..)?.graphemes(true).next()?;
        Some(anchor.min(head)..last + glyph.len())
    }

    pub(super) fn paint(&self, frame: &mut Frame, area: Rect, layout: &PreviewRows, index: usize) {
        let Some(bytes) = self.bytes(&layout.text) else {
            return;
        };
        let row = &layout.ranges[index];
        if bytes.end <= row.start || row.end <= bytes.start {
            return;
        }

        // The inverse title fill has the same monochrome treatment as selected
        // text. Lift it while selecting so only the selected cells are reversed.
        for point in area.positions() {
            let cell = &mut frame.buffer_mut()[point];
            if cell.bg == theme::LAVENDER {
                cell.set_style(theme::text());
            }
        }
        let mut x = area.x;
        for (offset, glyph) in layout.text[row.clone()].grapheme_indices(true) {
            let width = glyph_width(glyph).min(area.right() - x);
            let position = row.start + offset;
            if bytes.contains(&position) && layout.title_padding.binary_search(&position).is_err() {
                frame
                    .buffer_mut()
                    .set_style(Rect::new(x, area.y, width, 1), theme::text_selection());
            }
            x += width;
        }
    }
}

fn glyph_at(layout: &PreviewRows, index: usize, column: u16) -> Option<usize> {
    let row = layout.ranges.get(index)?;
    let mut x = 0;
    let mut last = None;
    for (offset, glyph) in layout.text[row.clone()].grapheme_indices(true) {
        x += glyph_width(glyph);
        if layout
            .title_padding
            .binary_search(&(row.start + offset))
            .is_ok()
        {
            continue;
        }
        last = Some(row.start + offset);
        if column < x {
            break;
        }
    }
    last
}

impl Preview {
    fn layout(&self) -> &PreviewRows {
        if self.rows.lines.len() > usize::from(self.height) && self.width > 1 {
            self.rows_with_scrollbar.as_ref().unwrap_or(&self.rows)
        } else {
            &self.rows
        }
    }

    pub(in crate::workspace) fn clear_selection(&mut self) {
        self.selection.reset();
    }

    pub(in crate::workspace) fn select_mouse(&mut self, mouse: MouseEvent) -> bool {
        let body = self.selection.body;
        let point = Position::new(mouse.column, mouse.row);
        let hit = || {
            if !body.contains(point) {
                return None;
            }
            let index = self.offset + usize::from(point.y - body.y);
            glyph_at(self.layout(), index, point.x - body.x)
        };

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let byte = hit();
                self.clear_selection();
                self.selection.press = byte;
                byte.is_some()
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(anchor) = self.selection.press else {
                    return false;
                };
                if let Some(head) = hit() {
                    self.selection.range = Some((anchor, head));
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) => self.selection.press.take().is_some(),
            _ => false,
        }
    }

    pub(in crate::workspace) fn copy_key(
        &mut self,
        key: KeyEvent,
        mode: EditorInputMode,
    ) -> Option<String> {
        let yank = mode == EditorInputMode::Vim
            && key.code == KeyCode::Char('y')
            && key.modifiers.is_empty();
        if !yank && !copy_key(key) {
            return None;
        }

        let selected = self.selected_text()?;
        if yank {
            self.clear_selection();
        }
        Some(selected)
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let layout = self.layout();
        let bytes = self.selection.bytes(&layout.text)?;
        let mut selected = String::new();
        let mut start = bytes.start;
        for &pad in &layout.title_padding {
            if bytes.contains(&pad) {
                selected.push_str(&layout.text[start..pad]);
                start = pad + 1;
            }
        }
        selected.push_str(&layout.text[start..bytes.end]);
        Some(selected)
    }

    pub(in crate::workspace) fn selection_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Esc && self.selection.range.is_some() {
            self.clear_selection();
            return true;
        }
        if key.modifiers != KeyModifiers::SHIFT || self.selection.body.is_empty() {
            return false;
        }

        let layout = self.layout();
        if layout.ranges.is_empty() {
            return false;
        }
        let (anchor, head) = match self.selection.range {
            Some(pair) => pair,
            None => {
                let Some(first) = layout
                    .ranges
                    .iter()
                    .skip(self.offset)
                    .find(|row| !row.is_empty())
                else {
                    return false;
                };
                let padding = layout.title_padding.binary_search(&first.start).is_ok();
                let start = first.start + usize::from(padding);
                (start, start)
            }
        };
        let text = &layout.text;
        let row = layout
            .ranges
            .partition_point(|range| range.start <= head)
            .saturating_sub(1);
        let line = &layout.ranges[row];
        let next = match key.code {
            KeyCode::Left => text[..head]
                .grapheme_indices(true)
                .next_back()
                .map(|(byte, _)| byte),
            KeyCode::Right if self.selection.range.is_none() => Some(head),
            KeyCode::Right => text[head..]
                .grapheme_indices(true)
                .nth(1)
                .map(|(byte, _)| head + byte),
            KeyCode::Home => glyph_at(layout, row, 0),
            KeyCode::End => glyph_at(layout, row, u16::MAX),
            KeyCode::Up | KeyCode::Down => {
                let column = text[line.start..head]
                    .graphemes(true)
                    .map(glyph_width)
                    .sum();
                let down = key.code == KeyCode::Down;
                let mut rows = 0..layout.ranges.len();
                let target = if down {
                    rows.find(|&i| i > row && !layout.ranges[i].is_empty())
                } else {
                    rows.rfind(|&i| i < row && !layout.ranges[i].is_empty())
                };
                target.and_then(|i| glyph_at(layout, i, column))
            }
            _ => return false,
        };
        let head = next.filter(|&byte| byte < text.len()).unwrap_or(head);
        let head = if layout.title_padding.binary_search(&head).is_ok() {
            if key.code == KeyCode::Left {
                head.saturating_sub(1)
            } else {
                head + 1
            }
        } else {
            head
        };
        let row = layout
            .ranges
            .partition_point(|range| range.start <= head)
            .saturating_sub(1);
        self.selection.range = Some((anchor, head));
        let height = usize::from(self.height.max(1));
        self.offset = self.offset.min(row).max((row + 1).saturating_sub(height));
        true
    }
}
