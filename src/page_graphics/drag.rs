use std::{
    cell::OnceCell,
    collections::HashMap,
    io::{self, Write},
    num::NonZeroU32,
    sync::Arc,
    time::Instant,
};

use image::{DynamicImage, RgbImage, imageops};
use ratatui::{
    Frame,
    layout::{Rect, Size},
};

use super::{
    GraphicsBackend, PageGraphics, PageKey, PreparedPage, UploadCheck, highlights,
    layout::PageSlice, terminal, thumbnail,
};
use crate::pdf::search::{Region, selection::Span};

struct DragRow {
    marks: Vec<Rect>,
    image: PreparedPage,
}

pub(super) struct DragPage {
    pub(super) painted_span: Option<Span>,
    clean: Arc<RgbImage>,
    marked: Arc<RgbImage>,
    content_height: u32,
    rows: HashMap<u16, DragRow>,
}

impl PageGraphics {
    pub(super) fn uses_selection_rows(&self) -> bool {
        matches!(self.backend, GraphicsBackend::Kitty(_))
            && (self.dragging_text() || self.selection.word_selected)
            && self.annotations.focused.is_none()
    }

    pub(super) fn retire_drag_pages(&mut self) {
        for (_, page) in self.drag_pages.drain() {
            page.retire(&mut self.retired);
        }
    }

    pub(super) fn draw_drag(&mut self, frame: &mut Frame, area: Rect) {
        // Cover the final endpoint until the regular selected page takes over.
        if self.occluded || (!self.uses_selection_rows() && self.drag_pages.is_empty()) {
            self.retire_drag_pages();
            return;
        }

        let Some(displayed) = &self.displayed else {
            return;
        };

        let picker = self.overlay_bounds();
        let discarded = OnceCell::new();
        let mut previous = std::mem::take(&mut self.drag_pages);
        for slice in &displayed.slices {
            let (slice, area) = slice.beside_drawer(area, self.drawer_right);
            let key = slice.key;
            if key != slice.prepared_key || key.selection.is_some() || area.is_empty() {
                continue;
            }

            let Some(span) = self.selection.span(key.page) else {
                continue;
            };
            let (Some(source), Some(clean)) =
                (self.backdrop.sources.get(&key), self.rasters.get(&key.page))
            else {
                continue;
            };

            let mut page = previous
                .remove(&key)
                .unwrap_or_else(|| DragPage::new(&self.backend, key.cells, source, clean));

            let lines = self.selection.highlights(PageKey {
                selection: Some(span),
                ..key
            });

            // The top row may carry the first upload of a newly exposed page.
            if let Some(upload) =
                thumbnail::take_upload(&mut frame.buffer_mut()[area.as_position()])
            {
                self.backdrop.uploads.push(upload);
            }

            // A picker can interrupt a row before the selected page is ready.
            // Keep the columns on its right and any upload under its first cell.
            page.draw_rows(
                area,
                slice,
                &self.backend,
                &lines,
                &mut self.retired,
                |image, row| {
                    let interrupted = picker.intersects(row);
                    image.draw_slice(frame, row, 0, slice.left, interrupted, &discarded);

                    if interrupted
                        && let Some(upload) =
                            thumbnail::take_upload(&mut frame.buffer_mut()[row.as_position()])
                    {
                        self.backdrop.uploads.push(upload);
                    }
                },
            );
            page.painted_span = Some(span);
            self.drag_pages.insert(key, page);
        }

        for (_, page) in previous {
            page.retire(&mut self.retired);
        }
    }
}

impl DragPage {
    fn new(
        backend: &GraphicsBackend,
        cells: Size,
        marked: &Arc<DynamicImage>,
        clean: &Arc<DynamicImage>,
    ) -> Self {
        let bounds = backend.reader_bounds(cells);
        let font = backend.cell();
        let content_height = terminal::content_height(marked, cells, font, bounds.1);
        let fit =
            |image| Arc::new(terminal::fit_bitmap(image, cells, font, bounds, None).into_rgb8());

        let unmarked = Arc::ptr_eq(clean, marked);
        let marked = fit(marked);
        let clean = if unmarked {
            Arc::clone(&marked)
        } else {
            fit(clean)
        };

        Self {
            painted_span: None,
            clean,
            marked,
            content_height,
            rows: HashMap::new(),
        }
    }

    fn retire(self, retired: &mut Vec<NonZeroU32>) {
        retired.extend(self.rows.values().filter_map(|row| row.image.uploaded_id()));
    }

    pub(super) fn recover_uploads(
        &mut self,
        writer: &mut impl Write,
        now: Instant,
        discarded: &OnceCell<Option<u64>>,
    ) -> io::Result<bool> {
        let mut replayed = false;
        for row in self.rows.values_mut() {
            replayed |= row.image.check_upload(writer, now, discarded)? == UploadCheck::Replayed;
        }
        Ok(replayed)
    }

    fn draw_rows(
        &mut self,
        area: Rect,
        slice: PageSlice,
        backend: &GraphicsBackend,
        lines: &[Region],
        retired: &mut Vec<NonZeroU32>,
        mut draw: impl FnMut(&mut PreparedPage, Rect),
    ) {
        let GraphicsBackend::Kitty(terminal) = backend else {
            return;
        };
        let cells = slice.key.cells;
        let page_height = self.marked.height();
        let bounds: Vec<_> = lines
            .iter()
            .map(|line| {
                let (x, y, right, bottom) =
                    highlights::pixel_bounds(self.marked.width(), self.content_height, *line);
                Rect::new(x as u16, y as u16, (right - x) as u16, (bottom - y) as u16)
            })
            .collect();

        // The terminal receives these rows in a single synchronized frame.
        for (row, target) in (slice.skip..).zip(area.rows()) {
            let top = slice.source_row(row, page_height);
            let height = slice.source_row(row + 1, page_height) - top;
            let strip = Rect::new(0, top as u16, self.marked.width() as u16, height as u16);
            let marks: Vec<_> = bounds
                .iter()
                .map(|line| line.intersection(strip))
                .filter(|mark| !mark.is_empty())
                .collect();
            if marks.is_empty() {
                continue;
            }

            if self.rows.get(&row).is_none_or(|old| old.marks != marks) {
                let pixels = self.paint_row(strip, &marks);
                let size = Size::new(cells.width, 1);
                let Ok(image) = terminal.prepare_page(pixels, size) else {
                    continue;
                };

                if let Some(old) = self.rows.insert(row, DragRow { marks, image }) {
                    retired.extend(old.image.uploaded_id());
                }
            }

            let current = self.rows.get_mut(&row).expect("prepared drag row");
            draw(&mut current.image, target);
        }
    }

    fn paint_row(&self, strip: Rect, marks: &[Rect]) -> DynamicImage {
        let top = u32::from(strip.y);
        let height = u32::from(strip.height);
        let mut pixels =
            imageops::crop_imm(&*self.marked, 0, top, self.marked.width(), height).to_image();

        // Restore the clean ink under the temporary tint, even where the
        // selection crosses saved highlights, search results or another line.
        for mark in marks {
            for pos in mark.positions() {
                let (x, y) = (u32::from(pos.x), u32::from(pos.y));
                pixels[(x, y - top)] =
                    highlights::tinted(self.clean[(x, y)], highlights::SELECTION);
            }
        }

        DynamicImage::ImageRgb8(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn selection_tints_original_ink_once_and_preserves_unselected_marks() {
        let clean = Rgb([80, 77, 55]);
        let saved = Rgb([80, 64, 20]);
        let page = DragPage {
            painted_span: None,
            clean: Arc::new(RgbImage::from_pixel(10, 20, clean)),
            marked: Arc::new(RgbImage::from_pixel(10, 20, saved)),
            content_height: 20,
            rows: HashMap::new(),
        };

        let strip = Rect::new(0, 10, 10, 10);
        let mark = Rect::new(3, 11, 5, 3);
        let pixels = page.paint_row(strip, &[mark, mark]).into_rgb8();
        assert_eq!(pixels[(2, 1)], saved);
        assert_eq!(
            pixels[(3, 1)],
            highlights::tinted(clean, highlights::SELECTION)
        );
        assert_eq!(pixels[(3, 4)], saved);
    }
}
