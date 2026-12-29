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
    let recent = &discovery.recent_searches;
    let mixed = !recent.is_empty() && recent.len() < SUGGESTED_SEARCHES.len();
    let mut rows = SUGGESTION_ROWS;
    let include_examples = !mixed || area.height >= rows + 2;
    if mixed && include_examples {
        rows += 2;
    } else if !include_examples {
        rows = 1 + 2 * recent.len() as u16;
    }

    let find_recent = area.height >= rows + 2 && workspace.can_find_recent_paper();
    let heading = workspace.artwork.borrow_mut().place(
        frame,
        area,
        crate::workspace::empty::Icon::Browse,
        SUGGESTION_WIDTH,
        rows + 2 * u16::from(find_recent),
    );
    let mut row = Rect::new(heading.x, heading.y, SUGGESTION_WIDTH, 1);

    let previous = recent.iter().map(|query| (query.as_str(), query.as_str()));
    let examples = SUGGESTED_SEARCHES.into_iter().filter(|(_, query)| {
        include_examples && !recent.iter().any(|text| text.eq_ignore_ascii_case(query))
    });
    for (index, (topic, query)) in previous
        .chain(examples)
        .take(SUGGESTED_SEARCHES.len())
        .enumerate()
    {
        if index == 0 || index == recent.len() {
            let title = if index < recent.len() {
                "Recent searches"
            } else {
                "Suggested searches"
            };
            frame.render_widget(Line::styled(title, theme::title(true)), row);
            row.y += 2;
        }

        let active = focused && discovery.paper_has_focus() && discovery.suggestion == Some(index);
        let text = crate::workspace::text::truncate(topic, usize::from(row.width - 2));
        let label = Line::styled(text, theme::page_title(active));
        frame.render_widget(theme::choice_line(label, active, focused), row);
        hits.suggestions.push((row, query.to_owned()));
        row.y += 2;
    }

    if find_recent {
        let button = theme::shortcuts(&[("r", "Find a recent paper…")]);
        row.width = button.width() as u16;
        frame.render_widget(button, row);
        hits.recent_papers = row;
    }
}
