use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::{Line, Span},
};

use crate::theme;

fn separator(area: Rect) -> &'static str {
    if area.width < theme::COMPACT_TAB_WIDTH {
        "|"
    } else {
        " | "
    }
}

const MODES: [PaperSideMode; 3] = [
    PaperSideMode::Chat,
    PaperSideMode::Notes,
    PaperSideMode::Citations,
];
pub(super) const SEGMENTS_WIDTH: u16 = " AI Chat  |  Notes  |  Citations ".len() as u16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum PaperSideMode {
    Chat,
    Notes,
    Citations,
}

impl PaperSideMode {
    fn label(self, compact: bool) -> &'static str {
        match self {
            Self::Chat if compact => "AI Chat",
            Self::Chat => " AI Chat ",
            Self::Notes if compact => "Notes",
            Self::Notes => " Notes ",
            Self::Citations if compact => "Citations",
            Self::Citations => " Citations ",
        }
    }
}

pub(super) fn mode_at(area: Rect, point: Position) -> Option<PaperSideMode> {
    segments(area)
        .into_iter()
        .find(|(_, bounds)| bounds.contains(point))
        .map(|(mode, _)| mode)
}

pub(super) fn segments(area: Rect) -> [(PaperSideMode, Rect); 3] {
    let compact = area.width < SEGMENTS_WIDTH;
    let mut x = area.x;
    MODES.map(|mode| {
        let width = mode.label(compact).len() as u16;
        let bounds = Rect::new(x, area.y, width, area.height);
        x = bounds.right().saturating_add(separator(area).len() as u16);
        (mode, bounds.intersection(area))
    })
}

pub(super) fn draw_heading(frame: &mut Frame, area: Rect, active: PaperSideMode) {
    let mut heading = Line::default();
    for mode in MODES {
        if mode != PaperSideMode::Chat {
            heading.push_span(Span::styled(separator(area), theme::muted()));
        }

        let label = mode.label(area.width < SEGMENTS_WIDTH);
        heading.push_span(Span::styled(label, theme::active_tab(mode == active)));
    }
    frame.render_widget(heading, area);
}

impl PaperSideMode {
    pub(super) fn from_visibility(notes: bool, citations: bool) -> Self {
        if notes {
            Self::Notes
        } else if citations {
            Self::Citations
        } else {
            Self::Chat
        }
    }
}

impl super::Workspace {
    pub(super) fn paper_side_mode(&self) -> PaperSideMode {
        PaperSideMode::from_visibility(self.notes.visible, self.citations.visible)
    }

    pub(super) fn showing_citations(&self) -> bool {
        self.paper_side_mode() == PaperSideMode::Citations
    }
}
