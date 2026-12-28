use ratatui::{
    Frame,
    layout::{Position, Rect, Size},
    style::{Color, Stylize},
    text::Line,
    widgets::Clear,
};

use super::{GraphicsBackend, Ink, PageGraphics, PreparedPage};
use crate::{action_picker, theme};

const CLEAR_LABEL: &str = "Clear all…";
const ACTION_ROWS: u16 = Ink::ALL.len() as u16 + 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaletteAction {
    Color(Ink),
    Clear,
}

impl PaletteAction {
    fn index(self) -> usize {
        match self {
            Self::Color(ink) => Ink::ALL.iter().position(|color| *color == ink).unwrap(),
            Self::Clear => Ink::ALL.len(),
        }
    }

    fn at(index: usize) -> Self {
        Ink::ALL
            .get(index)
            .copied()
            .map_or(Self::Clear, Self::Color)
    }
}

pub(super) struct PickerImage {
    pub(super) page: PreparedPage,
    pub(super) area: Rect,
    label: &'static str,
    active: Option<usize>,
}

impl PageGraphics {
    pub(crate) fn overlay_bounds(&self) -> Rect {
        if self.palette.is_some() {
            self.palette_area
        } else {
            self.selection.picker
        }
    }

    pub(super) fn palette_bounds(&self, area: Rect) -> Rect {
        if self.palette.is_none() || self.occluded {
            return Rect::ZERO;
        }

        // Leave room for a swatch, the longest color name and the current-color check.
        const MENU_WIDTH: u16 = 14;
        let width = MENU_WIDTH.min(area.width);
        let centered = Position::new(area.x + (area.width - width) / 2, area.y);
        let anchor = self.palette_anchor.unwrap_or(centered);
        let x = anchor.x.clamp(area.x, area.right() - width);

        // Use the spacer below the toolbar before covering any page text.
        let y = anchor.y.min(area.y);
        let height = (ACTION_ROWS + 1).min(area.bottom() - y);
        Rect::new(x, y, width, height)
    }

    pub(crate) fn can_clear_highlights(&self) -> bool {
        self.highlight_count() > 0 && !self.highlight_pending()
    }

    pub(crate) fn move_palette(&mut self, focused: PaletteAction, forward: bool) {
        let count = Ink::ALL.len() + usize::from(self.can_clear_highlights());
        let step = if forward { 1 } else { count - 1 };
        self.palette = Some(PaletteAction::at((focused.index() + step) % count));
    }

    // Short readers give up the divider first, then scroll with keyboard focus.
    fn palette_rows(
        &self,
        focused: PaletteAction,
    ) -> impl Iterator<Item = (Rect, Option<PaletteAction>)> {
        let height = usize::from(self.palette_area.height);
        let first = (focused.index() + 1).saturating_sub(height);
        let divider = self.palette_area.height > ACTION_ROWS;
        let colors = Ink::ALL
            .into_iter()
            .map(|ink| Some(PaletteAction::Color(ink)));
        let rows = colors
            .chain(divider.then_some(None))
            .chain([Some(PaletteAction::Clear)]);

        self.palette_area.rows().zip(rows.skip(first))
    }

    pub(crate) fn palette_action_at(&self, point: Position) -> Option<PaletteAction> {
        self.palette_rows(self.palette?)
            .find_map(|(row, action)| row.contains(point).then_some(action).flatten())
    }

    pub(super) fn draw_palette(&self, frame: &mut Frame, focused: PaletteAction) {
        frame.render_widget(Clear, self.palette_area);
        for (row, action) in self.palette_rows(focused) {
            let background = if action == Some(focused) {
                theme::ACCENT
            } else {
                theme::ELEVATED
            };

            let line = match action {
                Some(PaletteAction::Color(ink)) => {
                    let [red, green, blue] = ink.rgb();
                    let check = if ink == self.ink { "✓" } else { " " };
                    let mut line = Line::from(" ■ ".fg(Color::Rgb(red, green, blue)));
                    line.push_span(format!("{:<8}{check}", ink.name()).fg(theme::TEXT));
                    line
                }
                Some(PaletteAction::Clear) => {
                    let color = if self.can_clear_highlights() {
                        theme::TEXT
                    } else {
                        theme::MUTED
                    };
                    Line::from(format!(" {CLEAR_LABEL}")).fg(color)
                }
                None => Line::from("─".repeat(usize::from(row.width))).fg(theme::MUTED),
            };
            frame.render_widget(line.bg(background), row);
        }
    }

    pub(crate) fn set_theme(&mut self, theme: theme::ThemeName) {
        if self.theme != theme {
            self.retire_picker();
            self.theme = theme;
        }
    }

    pub(crate) fn picker_bounds(
        &mut self,
        area: Rect,
        anchor: Position,
        label: &'static str,
        active: Option<usize>,
    ) -> Rect {
        // A native bitmap cannot inherit Terminal's default foreground and background.
        let native = self.theme != theme::ThemeName::Terminal
            && !matches!(self.backend, GraphicsBackend::Halfblocks { .. });
        let bounds = action_picker::position(area, anchor, label, native);
        if !native || bounds.is_empty() || bounds.height != action_picker::image_height(label) {
            return bounds;
        }

        if let Some(image) = &self.picker_image
            && image.label == label
            && image.active == active
        {
            return bounds;
        }

        self.retire_picker();
        let Some(page) = self.prepare_picker(label, bounds.as_size(), active) else {
            return action_picker::position(area, anchor, label, false);
        };

        self.picker_image = Some(PickerImage {
            page,
            area: Rect::ZERO,
            label,
            active,
        });
        bounds
    }

    pub(crate) fn hover_picker(&mut self, point: Option<Position>) -> bool {
        let area = self.selection.picker;
        if area.is_empty() {
            return false;
        }

        let active = point.and_then(|point| self.picker_row_at(point));
        self.set_picker_row(active)
    }

    pub(crate) fn picker_open(&self) -> bool {
        !self.selection.picker.is_empty()
    }

    pub(crate) fn move_picker(&mut self, forward: bool) {
        let count = self.selection.picker_label.lines().count();
        let row = match (self.selection.active_row, forward) {
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        self.set_picker_row(Some(row));
    }

    fn set_picker_row(&mut self, active: Option<usize>) -> bool {
        let area = self.selection.picker;
        if active == self.selection.active_row {
            return false;
        }

        if let Some(image) = &self.picker_image {
            let label = image.label;
            let Some(page) = self.prepare_picker(label, area.as_size(), active) else {
                return false;
            };

            self.retire_picker();
            self.picker_image = Some(PickerImage {
                page,
                area,
                label,
                active,
            });
        }

        self.selection.active_row = active;
        true
    }

    fn prepare_picker(
        &self,
        label: &str,
        size: Size,
        active: Option<usize>,
    ) -> Option<PreparedPage> {
        let raster = action_picker::raster(label, size, active, self.theme.palette())?;
        let bounds = self.backend.reader_bounds(size);
        let fitted = raster.resize_exact(bounds.0, bounds.1, image::imageops::FilterType::Lanczos3);
        self.backend
            .prepare_region(&fitted, size, None, bounds)
            .ok()
    }

    pub(crate) fn draw_picker(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        label: &'static str,
        active: Option<usize>,
    ) {
        if area.is_empty() {
            return;
        }

        if let Some(image) = &mut self.picker_image
            && image.label == label
        {
            image.area = area;
            image.page.draw(frame, area, 0, 0);
        } else {
            let selected = if label.contains('\n') {
                active
            } else {
                Some(0)
            };
            action_picker::draw_text(frame, area, label, selected);
        }
    }

    pub(super) fn retire_picker(&mut self) {
        if let Some(image) = self.picker_image.take()
            && let Some(id) = image.page.uploaded_id()
        {
            self.retired.push(id);
        }
    }
}

// Rectangular native images must leave the control's cells uncovered.
pub(super) fn uncovered(area: Rect, picker: Rect) -> impl Iterator<Item = Rect> {
    let cut = area.intersection(picker);
    let mut regions = [area, Rect::ZERO, Rect::ZERO, Rect::ZERO];
    if !cut.is_empty() {
        regions = [
            Rect::new(area.x, area.y, area.width, cut.y - area.y),
            Rect::new(area.x, cut.y, cut.x - area.x, cut.height),
            Rect::new(cut.right(), cut.y, area.right() - cut.right(), cut.height),
            Rect::new(
                area.x,
                cut.bottom(),
                area.width,
                area.bottom() - cut.bottom(),
            ),
        ];
    }

    regions.into_iter().filter(|rect| !rect.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    use ratatui::{buffer::CellWidth, layout::Position};

    #[test]
    fn edge_placements_preserve_every_uncovered_pixel_region() {
        let area = Rect::new(4, 5, 20, 8);
        for point in [Position::new(0, 0), Position::new(40, 25)] {
            let label = "Ask AI chat";
            let picker = action_picker::position(area, point, label, false);
            assert_eq!(area.intersection(picker), picker);
            assert_eq!(action_picker::option(picker).height, 1);
            assert!(action_picker::option(picker).width >= label.cell_width());
            assert!(!action_picker::option(picker).contains(picker.as_position()));

            let pieces = uncovered(area, picker).collect::<Vec<_>>();
            for cell in area.positions() {
                let images = pieces.iter().filter(|rect| rect.contains(cell)).count();
                assert_eq!(images, usize::from(!picker.contains(cell)));
            }
        }
    }
}
