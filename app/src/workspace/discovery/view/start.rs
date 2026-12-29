use ratatui::{Frame, layout::Rect, text::Line};

use crate::{
    theme,
    workspace::discovery::{Discovery, SUGGESTED_SEARCHES, mouse::HitAreas},
};

const SUGGESTION_WIDTH: u16 = 30;
const SUGGESTION_ROWS: u16 = 1 + 2 * SUGGESTED_SEARCHES.len() as u16;

pub(super) fn fits(area: Rect, discovery: &Discovery) -> bool {
    area.width >= SUGGESTION_WIDTH
        && area.height >= SUGGESTION_ROWS + 2
        && discovery.input.is_none()
}

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    workspace: &crate::workspace::Workspace,
    focused: bool,
    hits: &mut HitAreas,
) {
    // Leave the existing idle message and a gap above the choices.
    let area = super::below_header(area, 2);
    let discovery = &workspace.discovery;
    let heading = workspace.artwork.borrow_mut().place(
        frame,
        area,
        crate::workspace::empty::Icon::Browse,
        SUGGESTION_WIDTH,
        SUGGESTION_ROWS,
    );
    let x = heading.x;
    let y = heading.y;
    frame.render_widget(
        Line::styled("Suggested searches", theme::title(true)),
        heading,
    );

    for (index, &(topic, _)) in SUGGESTED_SEARCHES.iter().enumerate() {
        let row = Rect::new(x, y + 2 + index as u16 * 2, SUGGESTION_WIDTH, 1);
        let active = focused && discovery.paper_has_focus() && discovery.suggestion == Some(index);
        let label = Line::styled(topic, theme::page_title(active));
        frame.render_widget(theme::choice_line(label, active, focused), row);
        hits.suggestions.push(row);
    }
}
