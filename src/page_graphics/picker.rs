use ratatui::{
    Frame,
    layout::{Position, Rect, Size},
    style::{Color, Stylize},
    text::Line,
    widgets::Clear,
};

use super::{GraphicsBackend, Ink, PageGraphics, PreparedPage};
use crate::{action_picker, theme};

pub(super) struct PickerImage {
    pub(super) page: PreparedPage,
    pub(super) area: Rect,
    label: &'static str,
    active: Option<usize>,
}

impl PageGraphics {
    pub(super) fn overlay_bounds(&self) -> Rect {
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
        let height = (Ink::ALL.len() as u16).min(area.bottom() - y);
        Rect::new(x, y, width, height)
    }

    // In short readers scroll enough to keep the focused color visible.
    fn palette_rows(&self, focused: Ink) -> impl Iterator<Item = (Rect, Ink)> {
        let index = Ink::ALL.iter().position(|ink| *ink == focused).unwrap();
        let first = (index + 1).saturating_sub(usize::from(self.palette_area.height));
        self.palette_area
            .rows()
            .zip(Ink::ALL.into_iter().skip(first))
    }

    pub(crate) fn palette_color_at(&self, point: Position) -> Option<Ink> {
        self.palette_rows(self.palette?)
            .find_map(|(row, ink)| row.contains(point).then_some(ink))
    }

    pub(super) fn draw_palette(&self, frame: &mut Frame, focused: Ink) {
        frame.render_widget(Clear, self.palette_area);
        for (row, ink) in self.palette_rows(focused) {
            let [red, green, blue] = ink.rgb();
            let check = if ink == self.ink { "✓" } else { " " };
            let background = if ink == focused {
                theme::SELECTION
            } else {
                theme::HOVER_ROW
            };

            let mut line = Line::from(" ■ ".fg(Color::Rgb(red, green, blue)));
            line.push_span(format!("{:<8}{check}  ", ink.name()).fg(theme::TEXT));
            frame.render_widget(line.bg(background), row);
        }
    }

    pub(crate) fn picker_bounds(
        &mut self,
        area: Rect,
        anchor: Position,
        label: &'static str,
    ) -> Rect {
        let native = !matches!(self.backend, GraphicsBackend::Halfblocks(_));
        let bounds = action_picker::position(area, anchor, label, native);
        if !native || bounds.is_empty() || bounds.height != action_picker::image_height(label) {
            return bounds;
        }

        if let Some(image) = &self.picker_image
            && image.label == label
            && image.active == Some(0)
        {
            return bounds;
        }

        self.retire_picker();
        let Some(page) = self.prepare_picker(label, bounds.as_size(), Some(0)) else {
            return action_picker::position(area, anchor, label, false);
        };

        self.picker_image = Some(PickerImage {
            page,
            area: Rect::ZERO,
            label,
            active: Some(0),
        });
        bounds
    }

    pub(crate) fn hover_picker(&mut self, point: Option<Position>) -> bool {
        let area = self.selection.picker;
        if area.is_empty() {
            return false;
        }

        let active = point.and_then(|point| self.picker_row_at(point));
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
        let raster = action_picker::raster(label, size, active)?;
        let bounds = self.backend.reader_bounds(size);
        let fitted = raster.resize_exact(bounds.0, bounds.1, image::imageops::FilterType::Lanczos3);
        self.backend
            .prepare_region(&fitted, size, None, bounds)
            .ok()
    }

    pub(crate) fn draw_picker(&mut self, frame: &mut Frame, area: Rect, label: &'static str) {
        if area.is_empty() {
            return;
        }

        if let Some(image) = &mut self.picker_image
            && image.label == label
        {
            image.area = area;
            image.page.draw(frame, area, 0, 0);
        } else {
            let active = if label.contains('\n') {
                self.selection.active_row
            } else {
                Some(0)
            };
            action_picker::draw_text(frame, area, label, active);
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
