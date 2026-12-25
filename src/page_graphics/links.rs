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
        // A Find result can arrive after the user focused a link on the previous view.
        if let Some(focus) = self.focused_link
            && !self.visible_links(document).contains(&focus)
        {
            self.clear_link_focus();
        }
    }

    fn visible_links(&self, document: &PdfDocument) -> Vec<(usize, usize)> {
        let Some(view) = &self.displayed else {
            return Vec::new();
        };
        if self.occluded || self.painted_area.is_empty() || self.can_retry {
            return Vec::new();
        }

        let mut links = Vec::new();
        for slice in &view.slices {
            let page = slice.key.page;
            let visible = slice.visible_region(view.size.width);
            for (index, link) in document.links(page).iter().enumerate() {
                if link.source.intersects(visible) {
                    links.push((page, index));
                }
            }
        }
        links
    }

    pub(crate) fn step_link(&mut self, document: &PdfDocument, reverse: bool) {
        let mut links = self.visible_links(document);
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
        self.visible_links(document)
            .contains(&focus)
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
