use super::{PageGraphics, PdfDocument, ReadingPosition};
use crate::pdf::{Destination, search::Region};

impl PageGraphics {
    pub(crate) fn has_link_focus(&self) -> bool {
        self.focused_link.is_some()
    }

    pub(crate) fn accepts_link_keys(&self, requested: ReadingPosition) -> bool {
        // Painting the focus outline can lag behind the next key on the same view.
        (self.presented || self.has_link_focus())
            && self.displayed_resume_position_for(requested).is_some()
    }

    pub(crate) fn clear_link_focus(&mut self) -> bool {
        self.focused_link.take().is_some()
    }

    pub(super) fn clear_offscreen_link_focus(&mut self, document: &PdfDocument) {
        if let Some(focus) = self.focused_link
            && !self.link_is_visible(document, focus)
        {
            self.clear_link_focus();
        }
    }

    fn visible_link_regions(&self) -> impl Iterator<Item = (usize, Region)> {
        let view = self
            .displayed
            .as_ref()
            .filter(|_| !self.occluded && !self.can_retry);
        let slices = view.into_iter().flat_map(|view| &view.slices);

        slices.copied().filter_map(move |mut slice| {
            // A resize can clip the retained frame before the new raster arrives.
            let area = slice.area(self.painted_area);
            if area.is_empty() {
                return None;
            }

            slice.rows = area.height;
            Some((slice.key.page, slice.visible_region(area.width)))
        })
    }

    fn link_is_visible(&self, document: &PdfDocument, (page, index): (usize, usize)) -> bool {
        let Some(link) = document.links(page).get(index) else {
            return false;
        };

        self.visible_link_regions()
            .any(|(number, region)| number == page && link.source.intersects(region))
    }

    pub(crate) fn step_link(&mut self, document: &PdfDocument, reverse: bool) {
        let mut links = Vec::new();
        for (page, visible) in self.visible_link_regions() {
            for (index, link) in document.links(page).iter().enumerate() {
                if link.source.intersects(visible) {
                    links.push((page, index));
                }
            }
        }

        if reverse {
            links.reverse();
        }

        let current = links
            .iter()
            .position(|link| Some(*link) == self.focused_link);
        self.focused_link = current
            .and_then(|index| links.get(index + 1))
            .or_else(|| links.first())
            .copied();
    }

    pub(crate) fn take_link(&mut self, document: &PdfDocument) -> Option<Destination> {
        let focus = self.focused_link.take()?;
        self.link_is_visible(document, focus)
            .then(|| document.links(focus.0)[focus.1].target)
    }

    pub(crate) fn reveal_link(&mut self, target: Destination) -> ReadingPosition {
        self.stop_following_selection();
        self.wheel_scroll = None;
        self.wheel_anchor = None;

        let point = Region {
            left: target.x,
            right: target.x,
            top: target.y,
            bottom: target.y,
        };
        self.layout.as_mut().unwrap().reveal(target.page, point)
    }
}
