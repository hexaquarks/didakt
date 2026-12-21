use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Margin, Position, Rect},
    text::Line,
    widgets::{Block, Clear},
};

use crate::theme;

const BORDER: u16 = 1;
const SIDE_PADDING: u16 = 2;
const HEIGHT: u16 = BORDER * 2 + 1;
// PDF glyphs often extend beyond the terminal row where the mouse was released.
const GAP: u16 = 1;

pub(crate) enum Placement {
    AtPointer,
    OutsideSelection { prefer_below: bool },
}

impl From<bool> for Placement {
    fn from(prefer_below: bool) -> Self {
        Self::OutsideSelection { prefer_below }
    }
}

pub(crate) fn position(
    area: Rect,
    anchor: Position,
    label: &str,
    placement: impl Into<Placement>,
) -> Rect {
    let minimum = label.cell_width() + BORDER * 2;
    if area.width < minimum || area.height < HEIGHT {
        return Rect::ZERO;
    }

    let width = (minimum + SIDE_PADDING * 2).min(area.width);
    let Placement::OutsideSelection { prefer_below } = placement.into() else {
        return Rect::new(anchor.x, anchor.y, width, HEIGHT).clamp(area);
    };

    let column = anchor.x.clamp(area.x, area.right() - 1);
    let row = anchor.y.clamp(area.y, area.bottom() - 1);
    let x = column
        .saturating_sub(width / 2)
        .clamp(area.x, area.right() - width);
    let above = row.saturating_sub(HEIGHT + GAP).max(area.y);
    let below = row.saturating_add(1 + GAP).min(area.bottom() - HEIGHT);
    let fits_above = row - area.y >= HEIGHT + GAP;
    let fits_below = area.bottom() - row > HEIGHT + GAP;

    if prefer_below && fits_below {
        return Rect::new(x, below, width, HEIGHT);
    }
    if !prefer_below && fits_above {
        return Rect::new(x, above, width, HEIGHT);
    }

    // Near the top of a compact reader, use the space beside the heading.
    if area.right() - column > width + GAP {
        let y = row.saturating_sub(HEIGHT - 1).max(area.y);
        return Rect::new(column + 1 + GAP, y, width, HEIGHT);
    }

    let y = if fits_above || (!fits_below && row - area.y > area.height / 2) {
        above
    } else {
        below
    };
    Rect::new(x, y, width, HEIGHT)
}

pub(crate) fn option(area: Rect) -> Rect {
    area.inner(Margin::new(BORDER, BORDER))
}

pub(crate) fn draw(frame: &mut Frame, area: Rect, label: &str) {
    let border = Block::bordered()
        .style(theme::dialog())
        .border_style(theme::dialog_title());
    frame.render_widget(Clear, area);
    frame.render_widget(border, area);

    let row = option(area);
    let selected = theme::dialog().bg(theme::ACCENT).fg(theme::ELEVATED).bold();
    frame.buffer_mut().set_style(row, selected);
    frame.render_widget(Line::raw(label).centered(), row);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_menu_stays_in_bounds_without_the_pdf_selection_gap() {
        let area = Rect::new(2, 3, 24, 10);
        let click = Position::new(8, 3);
        let menu = position(area, click, "Close", Placement::AtPointer);
        assert_eq!(menu.as_position(), click);
        assert_eq!(option(menu).y, click.y + 1);

        let corner = Position::new(area.right() - 1, area.bottom() - 1);
        let clamped = position(area, corner, "Close", Placement::AtPointer);
        assert_eq!(clamped.right(), area.right());
        assert_eq!(clamped.bottom(), area.bottom());
        assert_eq!(clamped.as_size(), menu.as_size());

        let selection = position(area, click, "Ask AI chat", true);
        assert_eq!(selection.y, click.y + 1 + GAP);
    }
}
