use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    text::{Line, Span},
};

use crate::{
    theme,
    workspace::{Workspace, pane_navigation::clamp_split_size, view::pane_with_shortcuts},
};

use super::{
    Pane,
    mouse::HitAreas,
    view::{MIN_DETAILS_COLUMNS, MIN_FINDINGS_COLUMNS, MIN_INLINE_PREVIEW_COLUMNS},
};

const MIN_SUBJECT_COLUMNS: u16 = 28;
pub(super) const SUBJECT_SCROLLBAR_COLUMNS: u16 = 1;
const HANDLE_COLUMNS: u16 = 2;
const MIN_SUBJECT_WIDTH: u16 = MIN_SUBJECT_COLUMNS + SUBJECT_SCROLLBAR_COLUMNS;
const MIN_SINGLE_PANE_COLUMNS: u16 = 53;
const MIN_SPLIT_WIDTH: u16 = 68;
// Leave Papers the same space it had at the narrowest two-pane layout.
const MIN_PAPERS_WIDTH: u16 = MIN_SPLIT_WIDTH - MIN_SUBJECT_WIDTH - HANDLE_COLUMNS;
const MIN_SPLIT_HEIGHT: u16 = 8;
const MIN_SPACED_HEADING_HEIGHT: u16 = 17;
const SHORTCUT_AND_RULE_ROWS: u16 = 2;
const HEADER_GAP: u16 = 2;
const BROWSE_TITLE: &str = "Browse";
const MIN_PADDED_WIDTH: u16 = 24;
// Preserve the result details and thumbnail budget in short Browse panes.
const MIN_INSET_BROWSE_HEIGHT: u16 = 27;

#[derive(Clone, Copy)]
pub(super) struct SubjectSplit {
    pub(super) subjects: Rect,
    pub(super) handle: Rect,
    pub(super) papers: Rect,
}

impl SubjectSplit {
    pub(super) fn moved(self, columns: i32) -> u16 {
        subject_width(
            i32::from(self.subjects.width) + columns,
            self.subjects.width + self.papers.width,
        )
    }
}

fn subject_width(requested: i32, available: u16) -> u16 {
    clamp_split_size(requested, available, MIN_SUBJECT_WIDTH, MIN_PAPERS_WIDTH)
}

pub(super) struct FormLayout {
    pub(super) body: Rect,
    heading: Rect,
}

impl FormLayout {
    pub(super) fn new(area: Rect, framed: bool, footer_rows: u16) -> Self {
        let inset = if framed {
            framed_inset(area)
        } else {
            Margin::new(u16::from(area.width >= MIN_PADDED_WIDTH), 0)
        };

        // Feedback uses the bottom inset in tall panes. In short panes, give it
        // the title spacer so the paper list and thumbnail still fit.
        let mut inner = area.inner(inset);
        let feedback_uses_gap = footer_rows > SHORTCUT_AND_RULE_ROWS && inset.vertical == 0;
        let heading_gap =
            u16::from(inner.height >= MIN_SPACED_HEADING_HEIGHT && !feedback_uses_gap);
        inner.height = area.height.saturating_sub(inset.vertical + footer_rows);

        let [heading, _, body] = Layout::vertical([
            Constraint::Length(u16::from(inner.height > 2)),
            Constraint::Length(heading_gap),
            Constraint::Min(0),
        ])
        .areas(inner);

        Self { body, heading }
    }

    pub(super) fn subject_split(&self, requested: Option<u16>) -> Option<SubjectSplit> {
        if self.body.width < MIN_SPLIT_WIDTH || self.body.height < MIN_SPLIT_HEIGHT {
            return None;
        }

        let requested = requested.unwrap_or(MIN_SUBJECT_WIDTH);
        let width = subject_width(i32::from(requested), self.body.width - HANDLE_COLUMNS);
        let [subjects, handle, papers] = Layout::horizontal([
            Constraint::Length(width),
            Constraint::Length(HANDLE_COLUMNS),
            Constraint::Fill(1),
        ])
        .areas(self.body);

        Some(SubjectSplit {
            subjects,
            handle,
            papers,
        })
    }

    pub(super) fn content_areas(&self, pane: Pane, split: Option<SubjectSplit>) -> [Rect; 2] {
        if let Some(split) = split {
            return [split.subjects, split.papers];
        }

        match pane {
            Pane::Categories => [self.body, Rect::default()],
            Pane::Papers => [Rect::default(), self.body],
        }
    }

    pub(super) fn draw_heading(
        &self,
        frame: &mut Frame,
        workspace: &Workspace,
        focused: bool,
        toggle: Option<Pane>,
        hits: &mut HitAreas,
    ) {
        let mut heading = self.heading;
        if heading.is_empty() {
            return;
        }

        let title_width = Line::raw(BROWSE_TITLE).width() as u16;
        if workspace.discovery.abstract_scroll.get().is_none() {
            let reserved = title_width
                + HEADER_GAP
                + toggle.map_or(0, |pane| pane.label().len() as u16 + HEADER_GAP);
            let available = heading.width.saturating_sub(reserved);
            let mut button = crate::workspace::provider_picker::button(
                workspace.editor_settings.browse_provider,
                available,
            );
            if workspace.discovery.input.is_some()
                && let Some(keycap) = button.spans.first_mut()
            {
                *keycap = Span::raw(" ".repeat(keycap.width()));
            }

            if button.width() <= usize::from(available) {
                hits.providers = draw_header_control(frame, &mut heading, button);
            }
        }

        if let Some(pane) = toggle {
            let label = pane.label();
            let mut control = theme::shortcuts(&[("Tab", label)]);
            if control.width() as u16 + HEADER_GAP + title_width > heading.width {
                control = Line::styled(label, theme::title(false).bg(theme::SELECTION));
            }

            hits.pane_toggle = draw_header_control(frame, &mut heading, control);
        }

        if heading.width >= title_width {
            let title = Line::from(Span::styled(BROWSE_TITLE, theme::page_title(focused)));
            frame.render_widget(workspace.destination.heading(title, heading.width), heading);
        }
    }
}

fn draw_header_control(frame: &mut Frame, heading: &mut Rect, line: Line<'_>) -> Rect {
    let width = heading.width.min(line.width() as u16);
    let area = Rect::new(heading.right() - width, heading.y, width, 1);
    frame.render_widget(line, area);
    heading.width = heading.width.saturating_sub(width + HEADER_GAP);
    area
}

fn framed_inset(area: Rect) -> Margin {
    // Keep the richest layout that already fits beside the subject column.
    let subjects_width = if area.width >= MIN_SPLIT_WIDTH {
        MIN_SUBJECT_WIDTH + HANDLE_COLUMNS
    } else {
        0
    };
    let minimum_width = [
        MIN_SINGLE_PANE_COLUMNS,
        MIN_SPLIT_WIDTH,
        subjects_width + MIN_INLINE_PREVIEW_COLUMNS,
        subjects_width + MIN_DETAILS_COLUMNS,
        subjects_width + MIN_FINDINGS_COLUMNS,
    ]
    .into_iter()
    .filter(|&width| area.width >= width)
    .max()
    .unwrap_or_default();

    let content = pane_with_shortcuts(area);
    let horizontal = (content.x - area.x).min((area.width - minimum_width) / 2);
    let vertical = if area.height >= MIN_INSET_BROWSE_HEIGHT {
        content.y - area.y
    } else {
        0
    };

    Margin::new(horizontal, vertical)
}

pub(super) fn draw_rule(frame: &mut Frame, area: Rect) {
    use ratatui::widgets::{Block, Borders};

    frame.render_widget(
        Block::default()
            .borders(Borders::TOP)
            .border_style(theme::muted()),
        area,
    );
}
