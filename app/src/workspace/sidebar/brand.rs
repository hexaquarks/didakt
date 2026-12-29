use std::{
    cell::{Cell, RefCell},
    io::{self, Write},
    num::NonZeroU32,
};

use ratatui::{Frame, layout::Rect, text::Line};

use crate::{
    page_graphics::{Thumbnail, ThumbnailRenderer},
    theme::{self, ThemeName},
};

use super::BRAND_ROWS;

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

    fn logo(&self, columns: u16) -> Option<Thumbnail> {
        // Transparent raster exports of docs/assets/didakt-{dark,light}.svg.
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
            .inline_icon(BRAND_ROWS, columns, ASPECT, |height| {
                let logo = image::load_from_memory(bytes).ok()?;
                Some(logo.resize(u32::MAX, height, image::imageops::FilterType::Lanczos3))
            })
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect) {
        let mut bounds = Rect::new(area.x + 1, area.y, area.width.saturating_sub(1), BRAND_ROWS);
        let mut artwork = self.artwork.borrow_mut();
        if artwork.is_none() {
            *artwork = self.logo(bounds.width);
        }

        if let Some(icon) = artwork.as_mut().filter(|icon| icon.fits(bounds.as_size())) {
            bounds.width = icon.width();
            self.upload
                .replace(icon.draw_rows(frame, bounds, 0..BRAND_ROWS, self.dimmed.get()));
        } else {
            bounds.width = bounds.width.min(WORDMARK.len() as u16);
            bounds.height = 1;
            frame.render_widget(
                Line::styled(WORDMARK, theme::title(true).fg(theme::ACCENT)),
                bounds,
            );
        }
        self.bounds.set(bounds);
    }
}
