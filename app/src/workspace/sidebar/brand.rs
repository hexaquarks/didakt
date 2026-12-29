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

    pub(in crate::workspace) fn draw_centered(&self, frame: &mut Frame, area: Rect) -> bool {
        let mut artwork = self.artwork.borrow_mut();
        if artwork.is_none() {
            *artwork = self.logo(area.height, area.width);
        }
        let Some(icon) = artwork.as_mut().filter(|icon| icon.fits(area.as_size())) else {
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
        let mut artwork = self.artwork.borrow_mut();
        if available_rows >= LOGO_ROWS && artwork.is_none() {
            *artwork = self.logo(LOGO_ROWS, bounds.width);
        }

        if available_rows >= LOGO_ROWS
            && let Some(icon) = artwork.as_mut()
            && icon.fits(bounds.as_size())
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
