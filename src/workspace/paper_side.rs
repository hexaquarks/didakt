use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::{Line, Span},
};

use crate::theme;

const SEGMENT_PADDING: &str = " ";
const SEPARATOR: &str = " | ";
const HEADER_GAP: &str = "  ";
const COMPACT_HEADER_GAP: &str = " ";
const CHAT_WIDTH: u16 = segment_width(PaperSideMode::Chat);
const NOTES_OFFSET: u16 = CHAT_WIDTH + SEPARATOR.len() as u16;
pub(super) const SEGMENTS_WIDTH: u16 = NOTES_OFFSET + segment_width(PaperSideMode::Notes);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PaperSideMode {
    Chat,
    Notes,
}

impl PaperSideMode {
    const fn label(self) -> &'static str {
        match self {
            Self::Chat => "AI Chat",
            Self::Notes => "Notes",
        }
    }

    pub(super) fn opposite(self) -> Self {
        match self {
            Self::Chat => Self::Notes,
            Self::Notes => Self::Chat,
        }
    }

    fn segment(self, active: Self) -> Span<'static> {
        let style = theme::active_tab(self == active);
        Span::styled(
            format!("{SEGMENT_PADDING}{}{SEGMENT_PADDING}", self.label()),
            style,
        )
    }
}

const fn segment_width(mode: PaperSideMode) -> u16 {
    (mode.label().len() + 2 * SEGMENT_PADDING.len()) as u16
}

pub(super) fn mode_at(area: Rect, point: Position) -> Option<PaperSideMode> {
    if !area.contains(point) {
        return None;
    }

    segments(area)
        .into_iter()
        .find(|(_, bounds)| bounds.contains(point))
        .map(|(mode, _)| mode)
}

pub(super) fn segments(area: Rect) -> [(PaperSideMode, Rect); 2] {
    let chat = Rect::new(area.x, area.y, CHAT_WIDTH, area.height);
    let notes = Rect::new(
        area.x.saturating_add(NOTES_OFFSET),
        area.y,
        segment_width(PaperSideMode::Notes),
        area.height,
    );

    [
        (PaperSideMode::Chat, chat.intersection(area)),
        (PaperSideMode::Notes, notes.intersection(area)),
    ]
}

pub(super) fn draw_heading(
    frame: &mut Frame,
    area: Rect,
    active: PaperSideMode,
    page: usize,
    copied: bool,
) {
    if area.is_empty() {
        return;
    }

    let heading = heading_line(active, page, usize::from(area.width), copied);
    frame.render_widget(heading, area);
}

fn heading_line(active: PaperSideMode, page: usize, width: usize, copied: bool) -> Line<'static> {
    let show_confirmation = active == PaperSideMode::Chat && copied;

    // At minimum width only the divider is free. Keep both tab targets intact.
    if show_confirmation && width <= usize::from(SEGMENTS_WIDTH) {
        return Line::from(vec![
            PaperSideMode::Chat.segment(active),
            Span::raw(" "),
            theme::copy_confirmation(1),
            Span::raw(" "),
            PaperSideMode::Notes.segment(active),
        ]);
    }

    let mut heading = Line::from(vec![
        PaperSideMode::Chat.segment(active),
        Span::styled(SEPARATOR, theme::muted()),
        PaperSideMode::Notes.segment(active),
    ]);

    // Reserve a gap and a checkmark before deciding whether the page number fits.
    const MIN_CONFIRMATION_WIDTH: usize = 2;
    let context_width = if show_confirmation {
        width.saturating_sub(MIN_CONFIRMATION_WIDTH)
    } else {
        width
    };

    let context = Span::styled(format!("PDF {page}"), theme::muted());
    let context_gap = if heading.width() + HEADER_GAP.len() + context.width() <= context_width {
        HEADER_GAP
    } else {
        COMPACT_HEADER_GAP
    };
    if heading.width() + context_gap.len() + context.width() <= context_width {
        heading.push_span(context_gap);
        heading.push_span(context);
    }

    if show_confirmation {
        let remaining = width.saturating_sub(heading.width());
        let confirmation = theme::copy_confirmation(remaining.saturating_sub(1));
        if remaining >= confirmation.width() {
            heading.push_span(" ".repeat(remaining - confirmation.width()));
            heading.push_span(confirmation);
        }
    }
    heading
}

impl super::Workspace {
    pub(super) fn paper_side_mode(&self) -> PaperSideMode {
        if self.notes.visible {
            PaperSideMode::Notes
        } else {
            PaperSideMode::Chat
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_width_replaces_only_the_divider_with_a_checkmark() {
        let width = usize::from(SEGMENTS_WIDTH);
        let line = heading_line(PaperSideMode::Chat, 7, width, true);
        assert_eq!(line.to_string(), " AI Chat  ✓  Notes ");
        assert_eq!(line.width(), width);

        let check = line.spans.iter().find(|span| span.content == "✓").unwrap();
        assert_eq!(check.style.fg, Some(theme::READING_FILL));
    }

    #[test]
    fn chat_confirmation_is_green_and_keeps_tabs_in_place() {
        for (width, label) in [(40, "✓ Copied"), (28, "✓"), (20, "✓")] {
            let line = heading_line(PaperSideMode::Chat, 7, width, true);
            assert_eq!(line.width(), width);
            assert!(line.to_string().starts_with(" AI Chat  |  Notes "));

            let confirmation = line.spans.last().unwrap();
            assert_eq!(confirmation.content, label);
            assert_eq!(confirmation.style.fg, Some(theme::READING_FILL));
        }

        let chat = heading_line(PaperSideMode::Chat, 7, 40, false);
        assert!(!chat.to_string().contains('✓'));

        let notes = heading_line(PaperSideMode::Notes, 7, 40, true);
        assert!(!notes.to_string().contains('✓'));
    }
}
