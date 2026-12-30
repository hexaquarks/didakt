use std::{collections::HashMap, sync::Arc};

use image::DynamicImage;
use ratatui::{
    Frame,
    buffer::{Buffer, CellDiffOption},
    layout::Rect,
};

use super::{
    GraphicsBackend, PageGraphics, PageKey, PreparedPage, layout::PageSlice, terminal, thumbnail,
};

#[derive(Default)]
pub(super) struct Backdrop {
    // A larger raster can replace the document cache while an older zoom is still displayed.
    pub(super) sources: HashMap<PageKey, Arc<DynamicImage>>,
    pub(super) pages: HashMap<PageKey, PreparedPage>,
    pub(super) uploads: Vec<String>,
    pub(super) regions: Vec<(PageSlice, Rect)>,
}

impl Backdrop {
    pub(super) fn draw_around_picker(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        slice: PageSlice,
        backend: &GraphicsBackend,
        page: &mut PreparedPage,
        picker: Rect,
    ) {
        // Fixed images cover terminal text. Kitty placeholders instead need
        // explicit source columns after the interruption and a safe upload cell.
        if let GraphicsBackend::Fixed(protocol) = backend {
            if let Some(source) = self.sources.get(&slice.prepared_key) {
                let regions = super::picker::uncovered(area, picker).collect::<Vec<_>>();
                terminal::draw_fixed_regions(frame, protocol, source, slice, area, &regions, false);
            } else {
                page.draw_cell_raster(frame, area, slice.skip, slice.left);
            }
            return;
        }

        page.draw_slice(
            frame,
            area,
            slice.skip,
            slice.left,
            true,
            &Default::default(),
        );
        if let Some(upload) = thumbnail::take_upload(&mut frame.buffer_mut()[area.as_position()]) {
            self.uploads.push(upload);
        }
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        slice: PageSlice,
        backend: &GraphicsBackend,
        original: &PreparedPage,
    ) {
        let key = slice.prepared_key;
        if matches!(
            backend,
            GraphicsBackend::Kitty(_) | GraphicsBackend::Herdr(_)
        ) && !self.pages.contains_key(&key)
            && let Some(raster) = self.sources.get(&key)
            && let Ok(page) = backend.prepare_backdrop(raster, key.cells)
        {
            self.pages.insert(key, page);
        }

        if key == slice.key
            && let Some(page @ PreparedPage::Kitty { .. }) = self.pages.get_mut(&key)
        {
            page.draw_slice(
                frame,
                area,
                slice.skip,
                slice.left,
                true,
                &Default::default(),
            );
            if let Some(upload) =
                thumbnail::take_upload(&mut frame.buffer_mut()[area.as_position()])
            {
                self.uploads.push(upload);
            }

            return;
        }

        if key != slice.key {
            original.draw_zoom_preview(frame, area, slice);
        } else {
            original.draw_cell_raster(frame, area, slice.skip, slice.left);
        }

        // Rectangular images cover text. Clear removes this temporary marker under
        // every dialog, including parent dialogs, before we place the images.
        if matches!(
            backend,
            GraphicsBackend::Herdr(_) | GraphicsBackend::Fixed(_)
        ) {
            for position in area.positions() {
                frame.buffer_mut()[position].set_diff_option(CellDiffOption::Skip);
            }
        }
    }
}

impl PageGraphics {
    pub(crate) fn finish_backdrop(&mut self, frame: &mut Frame) {
        if !self.occluded
            || self.displayed_area.is_empty()
            || !matches!(
                self.backend,
                GraphicsBackend::Herdr(_) | GraphicsBackend::Fixed(_)
            )
        {
            return;
        }

        let Some(displayed) = &self.displayed else {
            return;
        };

        for slice in &displayed.slices {
            let area = slice.area(self.displayed_area);
            let regions = visible_regions(frame.buffer_mut(), area);
            if regions.is_empty() {
                continue;
            }

            if let GraphicsBackend::Fixed(picker) = &self.backend {
                if let Some(source) = self.backdrop.sources.get(&slice.prepared_key) {
                    terminal::draw_fixed_regions(
                        frame, picker, source, *slice, area, &regions, true,
                    );
                }

                continue;
            }

            for region in regions {
                let mut clipped = *slice;
                clipped.left += region.x - area.x;
                clipped.skip += region.y - area.y;

                self.backdrop.regions.push((clipped, region));
            }
        }
    }
}

fn visible_regions(buffer: &mut Buffer, area: Rect) -> Vec<Rect> {
    let mut regions: Vec<Rect> = Vec::new();
    for row in area.rows() {
        let mut x = row.x;
        while x < row.right() {
            if buffer[(x, row.y)].diff_option != CellDiffOption::Skip {
                x += 1;
                continue;
            }

            let start = x;
            while x < row.right() && buffer[(x, row.y)].diff_option == CellDiffOption::Skip {
                buffer[(x, row.y)].set_diff_option(CellDiffOption::None);
                x += 1;
            }

            let above = regions
                .iter_mut()
                .rev()
                .find(|rect| rect.bottom() == row.y && rect.x == start && rect.right() == x);
            if let Some(rect) = above {
                rect.height += 1;
            } else {
                regions.push(Rect::new(start, row.y, x - start, 1));
            }
        }
    }
    regions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placements_cover_only_exposed_cells_around_stacked_dialogs() {
        let page = Rect::new(4, 3, 20, 12);
        let parent = Rect::new(6, 5, 10, 8);
        let child = Rect::new(10, 7, 12, 4);
        let mut buffer = Buffer::empty(page);

        for position in page.positions() {
            if !parent.contains(position) && !child.contains(position) {
                buffer[position].set_diff_option(CellDiffOption::Skip);
            }
        }

        let regions = visible_regions(&mut buffer, page);
        assert_eq!(regions.len(), 6);

        for position in page.positions() {
            let visible = !parent.contains(position) && !child.contains(position);
            let count = regions
                .iter()
                .filter(|rect| rect.contains(position))
                .count();
            assert_eq!(count, usize::from(visible));
            assert_eq!(buffer[position].diff_option, CellDiffOption::None);
        }
    }
}
