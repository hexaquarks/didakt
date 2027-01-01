use std::collections::VecDeque;

use super::Reader;
use crate::page_graphics::{PageGraphics, ViewAnchor};

const MAX_STOPS: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Jump {
    Link,
    Pages,
    Find,
    Back,
    Forward,
}

enum Target {
    Cancel(ViewAnchor),
    Stop(usize),
}

enum Outcome {
    Miss,
    Displayed,
}

#[derive(Clone)]
struct Trip {
    kind: Jump,
    origin: ViewAnchor,
    // A later step can still be loading after earlier steps succeeded.
    waiting: bool,
    distinct: bool,
    destination_index: Option<usize>,
}

#[derive(Clone, Default)]
pub(super) struct History {
    back: VecDeque<ViewAnchor>,
    forward: VecDeque<ViewAnchor>,
    trip: Option<Trip>,
}

fn push(stops: &mut VecDeque<ViewAnchor>, anchor: ViewAnchor) {
    if stops.len() == MAX_STOPS {
        stops.pop_front();
    }
    stops.push_back(anchor);
}

impl History {
    pub(super) fn begin(&mut self, kind: Jump, graphics: &PageGraphics) {
        if let Some(trip) = &mut self.trip
            && trip.kind == kind
            && matches!(kind, Jump::Find | Jump::Pages)
        {
            trip.waiting = true;
            return;
        }

        self.finish();
        self.trip = graphics.displayed_anchor().map(|origin| Trip {
            kind,
            origin,
            waiting: true,
            distinct: false,
            destination_index: None,
        });
    }

    // Defer branching until the group ends. A round trip leaves Forward intact.
    pub(super) fn finish(&mut self) {
        if let Some(trip) = self.trip.take() {
            self.branch(trip);
        }
    }

    pub(super) fn clear_find(&mut self) {
        if self
            .trip
            .as_ref()
            .is_some_and(|trip| trip.kind == Jump::Find)
        {
            self.finish();
        }
    }

    fn branch(&mut self, trip: Trip) {
        if trip.distinct {
            push(&mut self.back, trip.origin);
            self.forward.clear();
        }
    }

    fn target(&self, direction: Jump, graphics: &PageGraphics) -> Option<Target> {
        if let Some(trip) = &self.trip {
            // An immediate reversal cancels the cold request without spending an older stop.
            let reverse = if trip.kind == Jump::Back {
                Jump::Forward
            } else {
                Jump::Back
            };
            if trip.waiting && !trip.distinct && direction == reverse && !graphics.can_retry() {
                return Some(Target::Cancel(trip.origin.clone()));
            }
        }

        // Skip stops already reached by reading, but consume them only on success.
        let stops = if direction == Jump::Back {
            &self.back
        } else {
            &self.forward
        };
        stops
            .iter()
            .rposition(|stop| !graphics.at_anchor(stop))
            .map(Target::Stop)
    }

    fn destination(&mut self, direction: Jump, graphics: &PageGraphics) -> Option<ViewAnchor> {
        if self.trip.as_ref().is_some_and(|trip| trip.distinct) {
            if direction == Jump::Forward {
                return None;
            }
            self.finish();
        }

        let index = match self.target(direction, graphics)? {
            Target::Cancel(origin) => {
                self.trip = None;
                return Some(origin);
            }
            Target::Stop(index) => index,
        };

        let target = self.stacks(direction).0[index].clone();
        self.begin(direction, graphics);
        self.trip.as_mut()?.destination_index = Some(index);
        Some(target)
    }

    fn stacks(
        &mut self,
        direction: Jump,
    ) -> (&mut VecDeque<ViewAnchor>, &mut VecDeque<ViewAnchor>) {
        if direction == Jump::Back {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        }
    }

    fn update(&mut self, graphics: &PageGraphics, outcome: Outcome) {
        let mut trip = self.trip.take().expect("pending PDF jump");
        trip.waiting = false;
        if matches!(outcome, Outcome::Miss) {
            self.trip = Some(trip);
            return;
        }

        trip.distinct = !graphics.at_anchor(&trip.origin);

        match trip.kind {
            Jump::Find | Jump::Pages => self.trip = Some(trip),
            Jump::Link => self.branch(trip),
            Jump::Back | Jump::Forward => {
                let (from, to) = self.stacks(trip.kind);
                from.truncate(trip.destination_index.expect("history target"));
                if trip.distinct {
                    push(to, trip.origin);
                }
            }
        }
    }

    fn leave_pages(&mut self) {
        if let Some(trip) = &mut self.trip
            && trip.kind == Jump::Pages
        {
            // The final thumbnail can still be rendering when focus moves away.
            if trip.waiting {
                trip.kind = Jump::Link;
            } else {
                self.finish();
            }
        }
    }
}

impl Reader {
    pub(in crate::workspace) fn leave_pages(&mut self) {
        self.pages.get_mut().focused = false;
        self.pages.get_mut().drawer.editing = false;
        self.history.leave_pages();
    }

    /// Move between the page thumbnails or outline and the PDF. False at the outer edge.
    pub(in crate::workspace) fn step_outline(&mut self, right: bool) -> bool {
        let pages = self.pages.get_mut();
        if right != pages.focused || !pages.can_focus() {
            return false;
        }
        if right {
            self.leave_pages();
        } else {
            pages.focused = true;
        }
        true
    }

    pub(in crate::workspace) fn jump_to_page(&mut self, page: usize, graphics: &mut PageGraphics) {
        self.history.begin(Jump::Link, graphics);
        self.set_page(page, graphics);
    }

    fn jump_outcome(&self, graphics: &PageGraphics) -> Option<Outcome> {
        let trip = self.history.trip.as_ref()?;
        if !trip.waiting {
            return None;
        }

        let mut position = self.position;
        if trip.kind == Jump::Find {
            // The previous hit can redraw while extraction is locating the next one.
            let search = self.search.borrow();
            let search = search.as_ref()?;
            if self.search_field.is_some() || search.has_request() {
                return None;
            }

            // Find discards a failed reveal. Page jumps can still land on retry.
            let Some(hit) = search.presented.filter(|_| !graphics.can_retry()) else {
                return Some(Outcome::Miss);
            };
            position = hit;
        }

        graphics
            .presented_request(position)
            .then_some(Outcome::Displayed)
    }

    pub(in crate::workspace) fn record_jump(&mut self, graphics: &PageGraphics) {
        if let Some(position) = graphics.presented_highlight_position() {
            self.position = position;
        }

        if !self.pages.get_mut().focused {
            self.history.leave_pages();
        }

        if let Some(outcome) = self.jump_outcome(graphics) {
            self.history.update(graphics, outcome);
        }
    }

    pub(super) fn history_buttons(&self, graphics: &PageGraphics) -> (bool, bool) {
        // Paint the controls for this frame without committing until publication.
        let mut preview;
        let history = if let Some(outcome) = self.jump_outcome(graphics) {
            preview = self.history.clone();
            preview.update(graphics, outcome);
            &preview
        } else {
            &self.history
        };

        if let Some(trip) = &history.trip
            && trip.distinct
        {
            let back =
                !graphics.at_anchor(&trip.origin) || history.target(Jump::Back, graphics).is_some();
            return (back, false);
        }

        let back = history.target(Jump::Back, graphics).is_some();
        let forward = history.target(Jump::Forward, graphics).is_some();
        (back, forward)
    }

    pub(super) fn traverse(&mut self, direction: Jump, graphics: &mut PageGraphics) {
        let Some(anchor) = self.history.destination(direction, graphics) else {
            return;
        };

        self.release_search();
        graphics.restore_anchor(self.document().expect("open PDF"), &anchor);
        self.position = anchor.position;

        if graphics.has_focused_highlight() {
            self.uncover_highlight();
        }
    }
}
