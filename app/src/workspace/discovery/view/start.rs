use ratatui::{Frame, layout::Rect, style::Color, text::Line, widgets::Paragraph};

use crate::{
    theme,
    workspace::discovery::{Discovery, SUGGESTED_SEARCHES, mouse::HitAreas},
};

// A text rendition of the Didakt raven. Each cell holds two vertical pixels.
const RAVEN: [&str; 10] = [
    "    ▄          ▄",
    "     ▀█▄        ▀█▄",
    "       ██▄       ▀██▄",
    "       ███▄       ███",
    "  ▄████████  ▄▄███████",
    "▄█████▀▀▀▀▀ ██████████",
    "███▀     ▀   ▀▀███████",
    "███      ▄▄██████████▀",
    "▀█      ███▀█████████",
    "        ███  ▀█████▀",
];

const QUESTION_WIDTH: u16 = 30;
const QUESTION_ROWS: u16 = 1 + 2 * SUGGESTED_SEARCHES.len() as u16;
const RAVEN_WIDTH: u16 = 22;
const COLUMN_GAP: u16 = 8;
const RAVEN_HEIGHT: u16 = RAVEN.len() as u16;

pub(super) fn fits(area: Rect, discovery: &Discovery) -> bool {
    area.width >= QUESTION_WIDTH && area.height >= QUESTION_ROWS + 2 && discovery.input.is_none()
}

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    discovery: &Discovery,
    focused: bool,
    hits: &mut HitAreas,
) {
    // Leave the existing idle message and a gap above the choices.
    let area = super::below_header(area, 2);
    let with_raven = QUESTION_WIDTH + COLUMN_GAP + RAVEN_WIDTH;
    let show_raven = area.width >= with_raven && area.height >= RAVEN_HEIGHT;
    let width = if show_raven {
        with_raven
    } else {
        QUESTION_WIDTH
    };
    let left = area.x + (area.width - width) / 2;

    if show_raven {
        let top = area.y + (area.height - RAVEN_HEIGHT) / 2;
        // An RGB background would make the theme treat half blocks as PDF pixels.
        let style = theme::page_title(false).bg(Color::Reset);
        let logo = Paragraph::new(RAVEN.join("\n")).style(style);
        frame.render_widget(logo, Rect::new(left, top, RAVEN_WIDTH, RAVEN_HEIGHT));
    }

    let x = left + width - QUESTION_WIDTH;
    let y = area.y + (area.height - QUESTION_ROWS) / 2;
    let heading = Rect::new(x, y, QUESTION_WIDTH, 1);
    frame.render_widget(
        Line::styled("Suggested searches", theme::title(true)),
        heading,
    );

    for (index, &(question, _)) in SUGGESTED_SEARCHES.iter().enumerate() {
        let row = Rect::new(x, y + 2 + index as u16 * 2, QUESTION_WIDTH, 1);
        let active = focused && discovery.paper_has_focus() && discovery.suggestion == Some(index);
        let label = Line::styled(question, theme::page_title(active));
        frame.render_widget(theme::choice_line(label, active, focused), row);
        hits.suggestions.push(row);
    }
}
