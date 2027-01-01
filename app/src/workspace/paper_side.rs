use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::{Line, Span},
};

use super::{Focus, slide::Slide};
use crate::theme;

fn separator(area: Rect) -> &'static str {
    if area.width < theme::COMPACT_TAB_WIDTH {
        "|"
    } else {
        " | "
    }
}

const HIDE_SIDEBAR: &str = " Hide sidebar ";
const SHOW_SIDEBAR: &str = " Show sidebar ";
pub(super) const SHORT_TOGGLE_WIDTH: u16 = " Hide ".len() as u16;
pub(super) const TOGGLE_WIDTH: u16 = HIDE_SIDEBAR.len() as u16;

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
    pub(super) fn label(self, compact: bool) -> &'static str {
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

impl super::Workspace {
    pub(super) fn reader_sidebar_visible(&self) -> bool {
        self.reader
            .as_ref()
            .and_then(|reader| reader.sidebar_override)
            .unwrap_or(self.editor_settings.reader_sidebar)
    }

    pub(super) fn reveal_reader_sidebar(&mut self) {
        if let Some(reader) = &mut self.reader {
            reader.sidebar_override = Some(true);
        }
    }

    pub(super) fn reconcile_reader_sidebar(&mut self) {
        if self.reader.is_some() && !self.reader_sidebar_visible() {
            self.leave_reader_sidebar();
        }
    }

    pub(super) fn leave_reader_sidebar(&mut self) {
        self.pane_drag = None;
        self.citations.cancel_drag();
        self.assistant.cancel_list_drag();

        if self.focus.get() == Focus::Assistant {
            self.focus_pane(Focus::Content);
        }
        if self.last_work_pane == Focus::Assistant {
            self.last_work_pane = Focus::Content;
        }
        if self.zoom == Some(Focus::Assistant) {
            self.zoom = None;
        }
    }

    pub(super) fn toggle_reader_sidebar(&mut self) {
        if self.browse.is_some() || self.active_document().is_none() {
            return;
        }

        let before = self.workspace_layout(self.screen.get());
        if before.chat.is_empty() {
            self.pane_drag = None;
            self.zoom = None;
            self.reveal_reader_sidebar();
            if let Some(tab) = self.editor_settings.sidebar_tab {
                self.set_paper_side(tab);
            }
            self.focus_pane(Focus::Assistant);
        } else {
            if let Some(reader) = &mut self.reader {
                reader.sidebar_override = Some(false);
            }
            self.leave_reader_sidebar();
        }

        self.start_sidebar_slide(before.chat);
    }

    pub(super) fn start_sidebar_slide(&mut self, previous: Rect) {
        let layout = self.workspace_layout(self.screen.get());
        let pane = if previous.is_empty() {
            layout.chat
        } else {
            previous
        };
        if pane.is_empty() || pane.x <= layout.paper.x || pane.y != layout.paper.y {
            return;
        }

        if let Some(reader) = &mut self.reader {
            let previous = reader.sidebar_slide.map(|(_, slide)| slide);
            reader.sidebar_slide = Some((pane, Slide::start(previous)));
        }
    }

    pub(super) fn draw_sidebar_toggle(&self, frame: &mut Frame, area: Rect, shown: bool) {
        if area.is_empty() {
            return;
        }

        let style = ratatui::style::Style::new()
            .fg(theme::ACCENT)
            .bg(theme::RAISED_BUTTON)
            .bold();
        let label = match (shown, area.width == SHORT_TOGGLE_WIDTH) {
            (true, true) => " Hide ",
            (false, true) => " Show ",
            (true, false) => HIDE_SIDEBAR,
            (false, false) => SHOW_SIDEBAR,
        };
        frame.render_widget(Line::styled(label, style), area);
        if !self.overlay_open() {
            self.hover.borrow().paint(frame, area);
        }
    }
}
