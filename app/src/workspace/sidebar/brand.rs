use std::{
    cell::{Cell, RefCell},
    io::{self, Write},
    num::NonZeroU32,
};

use ratatui::{Frame, layout::Rect, text::Line};

use crate::{
    page_graphics::{IconDimming, Thumbnail, ThumbnailRenderer},
    theme::{self, ThemeName},
};

use super::{LOGO_ROWS, TITLE_ROWS};

const WORDMARK: &str = "DIDAKT";

#[derive(Default)]
pub(in crate::workspace) struct Brand {
    pub(in crate::workspace) bounds: Cell<Rect>,
    pub(in crate::workspace) renderer: ThumbnailRenderer,
    artwork: RefCell<Option<Thumbnail>>,
    theme: Cell<ThemeName>,
    dimmed: Cell<bool>,
    upload: RefCell<Option<String>>,
    retired: RefCell<Vec<NonZeroU32>>,
}

impl Brand {
    pub(in crate::workspace) fn begin_frame(&self, theme: ThemeName, dimmed: bool) {
        self.bounds.set(Rect::ZERO);
        self.dimmed.set(dimmed);
        if self.theme.replace(theme) != theme {
            self.retire();
        }
    }

    fn retire(&self) {
        if let Some(icon) = self.artwork.take() {
            self.retired.borrow_mut().extend(icon.uploaded_ids());
        }
    }

    pub(in crate::workspace) fn flush(&mut self, writer: &mut impl Write) -> io::Result<()> {
        if self.bounds.get().is_empty() {
            self.retire();
        }
        if let Some(upload) = self.upload.take() {
            writer.write_all(upload.as_bytes())?;
        }
        for id in self.retired.get_mut().drain(..) {
            self.renderer.delete(writer, id)?;
        }
        Ok(())
    }

    fn logo(&self, rows: u16, columns: u16) -> Option<Thumbnail> {
        // Export the README SVGs with viewBox="0 115 1976 460" to trim
        // the transparent space above the raven without stretching it.
        let theme = self.theme.get();
        if theme == ThemeName::Terminal {
            return None;
        }
        let bytes: &[u8] = if theme.palette().is_light() {
            include_bytes!("light.png")
        } else {
            include_bytes!("dark.png")
        };
        const ASPECT: f64 = 494.0 / 115.0;
        self.renderer
            .inline_icon(rows, columns, ASPECT, IconDimming::Darken, |height| {
                let logo = image::load_from_memory(bytes).ok()?;
                Some(logo.resize(u32::MAX, height, image::imageops::FilterType::Lanczos3))
            })
    }

    fn prepare_logo(&self, area: Rect) {
        // A one-column resize can add or remove the transparent centering column.
        if let Some(icon) = self.artwork.borrow().as_ref()
            && icon.height() == area.height
            && icon.width() <= area.width
            && icon.width() % 2 == area.width % 2
        {
            return;
        }

        self.retire();
        self.artwork.replace(self.logo(area.height, area.width));
    }

    pub(in crate::workspace) fn draw_centered(&self, frame: &mut Frame, area: Rect) -> bool {
        self.prepare_logo(area);
        let mut artwork = self.artwork.borrow_mut();
        let Some(icon) = artwork.as_mut() else {
            return false;
        };

        self.bounds.set(area);
        self.upload
            .replace(icon.draw_rows(frame, area, 0..area.height, false));
        frame
            .buffer_mut()
            .set_style(area, ratatui::style::Style::new().bg(theme::ELEVATED));
        true
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect, available_rows: u16) -> u16 {
        let mut bounds = Rect::new(area.x + 1, area.y, area.width.saturating_sub(1), LOGO_ROWS);
        if available_rows >= LOGO_ROWS {
            self.prepare_logo(bounds);
        }

        let mut artwork = self.artwork.borrow_mut();

        if available_rows >= LOGO_ROWS
            && let Some(icon) = artwork.as_mut()
        {
            // The transparent margin in the image supplies the text inset.
            bounds.x = area.x;
            bounds.width = icon.width();
            self.upload
                .replace(icon.draw_rows(frame, bounds, 0..LOGO_ROWS, self.dimmed.get()));
        } else {
            bounds.width = bounds.width.min(WORDMARK.len() as u16);
            bounds.height = TITLE_ROWS;
            frame.render_widget(
                Line::styled(WORDMARK, theme::title(true).fg(theme::ACCENT)),
                bounds,
            );
        }
        self.bounds.set(bounds);
        bounds.height
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page_graphics::PageGraphics;

    #[test]
    fn logos_keep_their_cell_footprint_across_display_scales() {
        for (width, height, expected_columns) in [
            (9, 20, 30),
            (16, 36, 30),
            (17, 37, 30),
            (18, 40, 30),
            (32, 72, 30),
            (800, 1600, 26),
        ] {
            let brand = Brand {
                renderer: PageGraphics::for_test_with_cell(width, height).thumbnail_renderer(),
                ..Brand::default()
            };
            let about = brand.logo(3, 62).unwrap();
            assert_eq!((about.width(), about.height()), (expected_columns, 3));

            let sidebar = brand.logo(2, 21).unwrap();
            assert_eq!(sidebar.height(), 2);
            assert!(sidebar.width() <= 21);
        }
    }

    #[test]
    fn resizing_about_recomputes_padding_before_falling_back_to_text() {
        let brand = Brand {
            renderer: PageGraphics::for_test_with_cell(18, 40).thumbnail_renderer(),
            ..Brand::default()
        };
        for (width, expected) in [(62, Some(30)), (29, Some(29)), (28, None), (62, Some(30))] {
            brand.prepare_logo(Rect::new(0, 0, width, 3));
            let columns = brand.artwork.borrow().as_ref().map(Thumbnail::width);
            assert_eq!(columns, expected);
        }

        brand.begin_frame(ThemeName::Terminal, false);
        brand.prepare_logo(Rect::new(0, 0, 62, 3));
        assert!(brand.artwork.borrow().is_none());
    }
}
